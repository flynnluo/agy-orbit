import { Button, Collapse, InlineConfirm, Popover, SegmentedTabs, StatusLed } from "../kit";
import { useEffect, useState } from "preact/hooks";
import { openLink } from "../bridge";
import {
  clampPct,
  fmtCountdown,
  fmtExactUptime,
  fmtRelativeAge,
  isHighMemSession,
  pctTone,
} from "../format";
import {
  ActivityIcon,
  ChevronIcon,
  EditIcon,
  ExternalIcon,
  GaugeBar,
  RefreshIcon,
  RotateIcon,
  StopSquareIcon,
} from "../icons";
import { ToggleSwitch, UnitNumberInput } from "./Controls";
import { callUiAction, nowTickSig, overviewSig, showToast, stopSession } from "../state";
import type { KeepAliveMode, SessionInfo } from "../types";

const AWAKE_MODE_OPTIONS = [
  { value: "kernel" as KeepAliveMode, label: "Kernel" },
  { value: "ssh" as KeepAliveMode, label: "SSH" },
] as const;

function ProbeAge({ sampledAt }: { sampledAt: number }) {
  return <span class="probe-age">{fmtRelativeAge(sampledAt, nowTickSig.value)}</span>;
}

function ProbeUptime({ uptimeSec, sampledAt }: { uptimeSec?: number | null; sampledAt?: number }) {
  return <span class="probe-mono">{fmtExactUptime(uptimeSec, sampledAt, nowTickSig.value)}</span>;
}

function AwakeCountdown({ nextPingAt }: { nextPingAt: number }) {
  return <span>Next in {fmtCountdown(nextPingAt, nowTickSig.value)}</span>;
}

export function SessionHeader({
  session,
  isBusy,
  stopping,
}: {
  session: SessionInfo;
  isBusy: boolean;
  stopping: boolean;
}) {
  const [confirmStop, setConfirmStop] = useState(false);
  const [showProbe, setShowProbe] = useState(false);
  const [probing, setProbing] = useState(false);
  const [showAwake, setShowAwake] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [renameDraft, setRenameDraft] = useState(session.name);

  useEffect(() => {
    setRenameDraft(session.name);
    setRenaming(false);
  }, [session.name]);

  const probe = session.probe;
  const m = probe?.metrics;
  const vramPct = m?.gpu ? clampPct(m.gpu.vramUsedMb, m.gpu.vramTotalMb) : 0;
  const ramPct = m?.ram ? clampPct(m.ram.usedMb, m.ram.totalMb) : 0;
  const diskPct = m?.disk ? clampPct(m.disk.usedGb, m.disk.totalGb) : 0;
  const ka = session.keepAlive;
  const isHm = isHighMemSession(session);

  const probeTitleParts: string[] = [];
  if (m?.gpu) {
    probeTitleParts.push(
      `${m.gpu.name}: ${(m.gpu.vramUsedMb / 1024).toFixed(1)}/${(m.gpu.vramTotalMb / 1024).toFixed(1)} GB · ${Math.round(m.gpu.utilPct)}% · ${Math.round(m.gpu.tempC)}°C`,
    );
  }
  if (m?.tpu) probeTitleParts.push(`TPU ${m.tpu.name} (${m.tpu.devices})`);
  if (m?.ram) {
    probeTitleParts.push(
      `RAM ${(m.ram.usedMb / 1024).toFixed(1)}/${(m.ram.totalMb / 1024).toFixed(1)} GB${m.cpu?.cores ? ` · ${m.cpu.cores} vCPU` : ""}`,
    );
  }
  const probeHasErr = Boolean(probe?.ok === false && !probe?.skipped);
  const probeTooltip =
    probeTitleParts.length > 0
      ? probeTitleParts.join("\n")
      : probeHasErr && probe?.error
        ? `Telemetry error: ${probe.error}`
        : "Toggle VM telemetry details";

  const awakeFallback = ka?.lastResult === "ok_kernel_fallback";
  const awakeWarn = Boolean(ka?.enabled && (awakeFallback || (ka.consecutiveFailures || 0) > 0));
  const awakeErr = Boolean(!ka?.enabled && ka?.lastResult === "error");
  const awakeCls = awakeErr ? "err" : awakeWarn ? "warn" : ka?.enabled ? "on" : "";
  const awakeStatusTag = awakeErr
    ? { label: "ERROR", tone: "err" }
    : awakeFallback
      ? { label: "FALLBACK", tone: "warn" }
      : ka?.enabled
        ? { label: "ON", tone: "ok" }
        : { label: "OFF", tone: "muted" };

  const triggerProbe = async () => {
    if (probing) return;
    setProbing(true);
    try {
      await callUiAction("probe_now", { sessionName: session.name });
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      window.setTimeout(() => setProbing(false), 320);
    }
  };

  const commitRename = async () => {
    const next = renameDraft.trim();
    setRenaming(false);
    if (!next || next === session.name) {
      setRenameDraft(session.name);
      return;
    }
    try {
      await callUiAction("rename_session", { oldName: session.name, newName: next });
      showToast(`Renamed to '${next}'.`);
    } catch (err) {
      setRenameDraft(session.name);
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const updateAwake = async (
    patch: Partial<{ enabled: boolean; mode: KeepAliveMode; intervalMin: number; maxHours: number; stopOnExpire: boolean }>,
  ) => {
    try {
      const settings = overviewSig.peek()?.settings;
      await callUiAction("keepalive_update", {
        sessionName: session.name,
        enabled: patch.enabled ?? Boolean(ka?.enabled),
        mode: patch.mode ?? ka?.mode ?? settings?.defaultKeepAliveMode ?? "kernel",
        intervalMin: patch.intervalMin ?? ka?.intervalMin ?? settings?.defaultKeepAliveIntervalMin ?? 10,
        maxHours: patch.maxHours ?? ka?.maxHours ?? settings?.defaultKeepAliveMaxHours ?? 4,
        stopOnExpire: patch.stopOnExpire ?? Boolean(ka?.stopOnExpire),
      });
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const openWeb = async () => {
    if (session.webUrl) {
      await openLink(session.webUrl);
      return;
    }
    try {
      const res = await callUiAction<{ url: string }>("get_url", { sessionName: session.name });
      if (res.url) await openLink(res.url);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <section class={`session-card${isBusy ? " is-busy" : ""}`}>
      <div class="cap-top">
        <div class="cap-left">
          <StatusLed tone={isBusy ? "streaming" : "idle"} size="md" />
          {renaming ? (
            <input
              class="cap-rename-in"
              value={renameDraft}
              autoFocus
              onInput={(e) => setRenameDraft((e.target as HTMLInputElement).value)}
              onBlur={() => void commitRename()}
              onKeyDown={(e) => {
                if (e.key === "Enter") void commitRename();
                if (e.key === "Escape") {
                  setRenameDraft(session.name);
                  setRenaming(false);
                }
              }}
            />
          ) : (
            <span class="cap-title-wrap">
              <span class="cap-title" onDblClick={() => setRenaming(true)} title="Double-click to rename session">
                {session.name}
              </span>
              <span class="code-tag tone-muted">{session.hardwareLabel}</span>
              {isHm && <span class="hm-badge" title="High-RAM machine shape">HM</span>}
              <button
                type="button"
                class="cap-rename-btn"
                onClick={() => setRenaming(true)}
                title="Rename session"
                aria-label="Rename session"
              >
                <EditIcon size={12} />
              </button>
            </span>
          )}
        </div>
        <button
          class={`cap-probe-btn ${showProbe ? "active" : ""} ${probeHasErr ? "is-err" : ""}`}
          onClick={() => setShowProbe(!showProbe)}
          aria-expanded={showProbe}
          title={probeTooltip}
        >
          {m?.gpu && (
            <span class="bar-chip">
              <span class="bar-lbl">VRAM</span>
              <span class="micro-track">
                <span class={`micro-fill ${pctTone(vramPct)}`} style={`--p:${(Math.max(0, Math.min(100, vramPct)) / 100).toFixed(4)}`} />
              </span>
              <span class="bar-pct">{Math.round(vramPct)}%</span>
            </span>
          )}
          {!m?.gpu && m?.tpu && (
            <span class="bar-chip">
              <span class="code-tag tone-info">TPU×{m.tpu.devices}</span>
            </span>
          )}
          {(m?.gpu || m?.tpu) && m?.ram && <span class="bar-sep" aria-hidden="true" />}
          {m?.ram && (
            <span class="bar-chip">
              <span class="bar-lbl">RAM</span>
              <span class="micro-track">
                <span class={`micro-fill ${pctTone(ramPct)}`} style={`--p:${(Math.max(0, Math.min(100, ramPct)) / 100).toFixed(4)}`} />
              </span>
              <span class="bar-pct">{Math.round(ramPct)}%</span>
            </span>
          )}
          {!m?.gpu && !m?.tpu && !m?.ram && (
            <>
              {probeHasErr && <StatusLed tone="error" size="sm" />}
              <span class={`bar-lbl${probeHasErr ? " tone-err" : ""}`}>
                {probeHasErr
                  ? probe?.sshErrorKind
                    ? `Telemetry · ${probe.sshErrorKind}`
                    : "Telemetry err"
                  : "Telemetry"}
              </span>
            </>
          )}
          <span class="probe-chev" aria-hidden="true">
            <ChevronIcon size={12} dir={showProbe ? "down" : "right"} />
          </span>
        </button>
      </div>

      <div class="cap-acts">
        <Popover
          open={showAwake}
          onOpenChange={setShowAwake}
          align="start"
          class="awake-pop-card"
          trigger={
            <button
              type="button"
              class={`awake-pill ${awakeCls}`}
              onClick={() => setShowAwake((v) => !v)}
              aria-expanded={showAwake}
              title="Configure Awake (keep-alive) for this session"
            >
              <ActivityIcon size={12} />
              <span>{ka?.enabled ? `Awake · ${ka.intervalMin}m` : "Awake"}</span>
            </button>
          }
        >
          <div class="awake-pop-head">
            <span class="row-gap">
              <b>Keep Awake</b>
              <span class={`ui-badge tone-${awakeStatusTag.tone}`}>{awakeStatusTag.label}</span>
            </span>
            <Button
              variant={ka?.enabled ? "subtle" : "primary"}
              size="xs"
              onClick={() => void updateAwake({ enabled: !ka?.enabled })}
            >
              {ka?.enabled ? "Turn Off" : "Turn On"}
            </Button>
          </div>
          <div class="awake-pop-row">
            <span class="awake-lbl">Mode</span>
            <SegmentedTabs
              options={AWAKE_MODE_OPTIONS}
              value={ka?.mode || overviewSig.peek()?.settings.defaultKeepAliveMode || "kernel"}
              ariaLabel="Keep-awake mode"
              class="cs-mode-tabs"
              onChange={(mode) => void updateAwake({ mode })}
            />
          </div>
          <div class="awake-pop-row">
            <span class="awake-lbl">Interval</span>
            <UnitNumberInput
              value={ka?.intervalMin ?? 10}
              unit="min"
              min={2}
              max={30}
              integer
              width={92}
              ariaLabel="Keep-awake interval in minutes"
              onCommit={(v) => void updateAwake({ intervalMin: v })}
            />
          </div>
          <div class="awake-pop-row">
            <span class="awake-lbl">Max duration</span>
            <UnitNumberInput
              value={ka?.maxHours ?? 4}
              unit="h"
              min={0.5}
              max={24}
              step={0.5}
              width={92}
              ariaLabel="Keep-awake max duration in hours"
              onCommit={(v) => void updateAwake({ maxHours: v })}
            />
          </div>
          <div class="awake-pop-row">
            <span class="awake-lbl">Stop VM on expire</span>
            <ToggleSwitch
              checked={Boolean(ka?.stopOnExpire)}
              ariaLabel="Stop VM when max duration expires"
              onChange={(checked) => void updateAwake({ stopOnExpire: checked })}
            />
          </div>
          <div class="awake-pop-foot">
            <span>{ka?.enabled && ka?.nextPingAt ? <AwakeCountdown nextPingAt={ka.nextPingAt} /> : "Idle timer paused"}</span>
            {ka?.lastResult && <span class="probe-mono">{ka.lastResult}</span>}
          </div>
          {ka?.lastError && <div class="muted-note err-text">{ka.lastError}</div>}
        </Popover>
        <Button variant="ghost" size="xs" class="cap-act-btn" onClick={() => void openWeb()} title="Open runtime in Colab Web">
          <span>Web</span>
          <ExternalIcon size={12} />
        </Button>
        <Button variant="ghost" size="xs" class="cap-act-btn" onClick={() => void callUiAction("restart_kernel", { sessionName: session.name })} title="Restart Kernel" aria-label="Restart Kernel">
          <RotateIcon size={12} />
          <span>Restart</span>
        </Button>
        {session.status === "busy" && (
          <Button variant="ghost" size="xs" tone="warn" class="cap-act-btn" onClick={() => void callUiAction("interrupt", { sessionName: session.name })}>
            <StopSquareIcon size={10} />
            <span>Stop Run</span>
          </Button>
        )}
        <span class="grow" />
        {confirmStop ? (
          <InlineConfirm
            label={stopping ? "Stopping…" : "Stop VM"}
            disabled={stopping}
            cancelLabel="Cancel stop"
            onConfirm={() => {
              setConfirmStop(false);
              void stopSession(session.name);
            }}
            onCancel={() => setConfirmStop(false)}
          />
        ) : (
          <button
            type="button"
            class="stop-btn"
            disabled={stopping}
            onClick={() => setConfirmStop(true)}
            title="Terminate this Colab runtime"
          >
            <StopSquareIcon size={10} />
            <span>{stopping ? "…" : "Stop"}</span>
          </button>
        )}
      </div>

      <Collapse open={showProbe} unmountOnClose>
        <div class="probe-drawer">
          <div class="probe-head">
            <span class="probe-head-left">
              <span class="probe-title">Telemetry</span>
              {probe?.source && (
                <span class={`ui-badge tone-${probe.source === "ssh" ? "ok" : "info"}`}>
                  {probe.source.toUpperCase()}
                </span>
              )}
              {probe?.sampledAt ? <ProbeAge sampledAt={probe.sampledAt} /> : null}
            </span>
            <Button
              variant="subtle"
              iconOnly
              size="sm"
              aria-busy={probing}
              onClick={() => void triggerProbe()}
              title="Refresh telemetry"
              aria-label="Refresh telemetry"
            >
              <RefreshIcon size={14} class={probing ? "cs-spin-smooth" : undefined} />
            </Button>
          </div>
          {(probe?.sshWarning || (probe?.ok === false && probe?.error)) && (
            <div class="probe-note">{probe.sshWarning || probe.error}</div>
          )}
          {m ? (
            <div class="probe-grid">
              {m.gpu && (
                <div class="probe-tile">
                  <div class="probe-tile-head">
                    <span>GPU</span>
                    <span class="probe-pct">{Math.round(vramPct)}%</span>
                  </div>
                  <div class="probe-val">
                    {(m.gpu.vramUsedMb / 1024).toFixed(1)} / {(m.gpu.vramTotalMb / 1024).toFixed(1)} GB
                  </div>
                  <GaugeBar pct={vramPct} />
                  <div class="probe-meta-row">
                    <span>Util {Math.round(m.gpu.utilPct)}% · {Math.round(m.gpu.tempC)}°C</span>
                    <span class="probe-mono" title={m.gpu.name}>{m.gpu.name}</span>
                  </div>
                </div>
              )}
              {!m.gpu && m.tpu && (
                <div class="probe-tile">
                  <div class="probe-tile-head">
                    <span>TPU</span>
                    <span class="code-tag tone-info">{m.tpu.devices} dev</span>
                  </div>
                  <div class="probe-val">{m.tpu.name}</div>
                  <div class="probe-meta-row"><span>Accelerator detected</span></div>
                </div>
              )}
              {m.ram && (
                <div class="probe-tile">
                  <div class="probe-tile-head">
                    <span>RAM</span>
                    <span class="probe-pct">{Math.round(ramPct)}%</span>
                  </div>
                  <div class="probe-val">
                    {(m.ram.usedMb / 1024).toFixed(1)} / {(m.ram.totalMb / 1024).toFixed(1)} GB
                  </div>
                  <GaugeBar pct={ramPct} />
                  <div class="probe-meta-row">
                    <span>Host memory{m.cpu?.cores ? ` · ${m.cpu.cores} vCPU` : ""}</span>
                  </div>
                </div>
              )}
              {m.disk && (
                <div class="probe-tile">
                  <div class="probe-tile-head">
                    <span>Disk</span>
                    <span class="probe-pct">{Math.round(diskPct)}%</span>
                  </div>
                  <div class="probe-val">
                    {m.disk.usedGb.toFixed(1)} / {m.disk.totalGb.toFixed(1)} GB
                  </div>
                  <GaugeBar pct={diskPct} />
                  <div class="probe-meta-row">
                    <span>{m.disk.freeGb.toFixed(1)} GB free</span>
                    <span class="probe-mono" title={m.disk.path}>{m.disk.path}</span>
                  </div>
                </div>
              )}
              <div class="probe-tile">
                <div class="probe-tile-head">
                  <span>System</span>
                  <span class={`ui-badge tone-${m.driveMounted ? "ok" : "muted"}`}>
                    {m.driveMounted ? "Drive ON" : "Drive OFF"}
                  </span>
                </div>
                <div class="probe-kv">
                  <span>Load</span>
                  <span class="probe-mono">{m.loadAvg ? m.loadAvg.map((v) => v.toFixed(2)).join(" / ") : "—"}</span>
                </div>
                <div class="probe-kv">
                  <span>Uptime</span>
                  <ProbeUptime uptimeSec={m.uptimeSec} sampledAt={probe?.sampledAt} />
                </div>
                <div class="probe-kv">
                  <span>Python</span>
                  <span class="probe-mono">{m.pythonVersion || "—"}</span>
                </div>
              </div>
            </div>
          ) : (
            <div class="muted-note">No probe snapshot yet — click refresh to sample telemetry.</div>
          )}
        </div>
      </Collapse>
    </section>
  );
}
