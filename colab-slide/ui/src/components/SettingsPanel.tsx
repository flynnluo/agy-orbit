import { Button, Collapse, CustomSelect, SegmentedTabs, StatusLed, type LedTone } from "../kit";
import { useEffect, useRef, useState } from "preact/hooks";
import { copyText } from "../format";
import { CheckIcon, ChevronIcon, CopyIcon, RefreshIcon } from "../icons";
import {
  diagDoneSig,
  diagRefreshingSig,
  overviewSig,
  refreshDiagnostics,
  saveSettings,
  settingsSectionSig,
  showToast,
  triggerDiagnosticsRefresh,
} from "../state";
import type { AuthProvider, KeepAliveMode, ProbeIntervalSec } from "../types";
import { ToggleSwitch, UnitNumberInput } from "./Controls";

const AUTH_OPTIONS = [
  { value: "oauth2" as AuthProvider, label: "OAuth2" },
  { value: "adc" as AuthProvider, label: "ADC" },
] as const;

const PROBE_INTERVAL_OPTIONS = [
  { value: "0", label: "Off" },
  { value: "10", label: "10s" },
  { value: "30", label: "30s" },
  { value: "60", label: "60s" },
  { value: "180", label: "3m" },
  { value: "300", label: "5m" },
] as const;

const KEEPALIVE_MODE_OPTIONS = [
  { value: "kernel" as KeepAliveMode, label: "Kernel" },
  { value: "ssh" as KeepAliveMode, label: "SSH" },
] as const;

function isValidWebUrl(raw: string): boolean {
  if (!raw) return true;
  try {
    const u = new URL(raw);
    return u.protocol === "https:" || u.protocol === "http:";
  } catch {
    return false;
  }
}

export function SettingsPanel() {
  const ov = overviewSig.value;
  const requestedSection = settingsSectionSig.value;
  const guardRef = useRef<HTMLDivElement>(null);
  const autoLoadedRef = useRef(false);

  const savedWebUrl = ov?.settings.defaultWebUrl || "";
  const savedDlDir = ov?.settings.downloadDir || "~/Downloads";

  const [webUrlDraft, setWebUrlDraft] = useState(savedWebUrl);
  const [dlDirDraft, setDlDirDraft] = useState(savedDlDir);
  const [showDiagDetails, setShowDiagDetails] = useState(false);
  const [guardHighlight, setGuardHighlight] = useState(false);
  const [savingPaths, setSavingPaths] = useState(false);
  const [copiedDiag, setCopiedDiag] = useState(false);

  useEffect(() => {
    setWebUrlDraft(savedWebUrl);
  }, [savedWebUrl]);

  useEffect(() => {
    setDlDirDraft(savedDlDir);
  }, [savedDlDir]);

  // Auto-load environment diagnostics once when Settings opens if not yet populated.
  useEffect(() => {
    if (!ov || ov.diagnostics || diagRefreshingSig.peek() || autoLoadedRef.current) return;
    autoLoadedRef.current = true;
    void refreshDiagnostics(true).catch(() => {});
  }, [ov]);

  useEffect(() => {
    if (requestedSection !== "guard") return;
    settingsSectionSig.value = null;
    guardRef.current?.scrollIntoView({ behavior: "smooth", block: "nearest" });
    setGuardHighlight(true);
    const t = window.setTimeout(() => setGuardHighlight(false), 1250);
    return () => window.clearTimeout(t);
  }, [requestedSection]);

  if (!ov) return null;
  const { settings, diagnostics } = ov;
  const diagLoading = diagRefreshingSig.value;

  const authLed: LedTone = diagnostics?.auth?.ok
    ? "idle"
    : diagnostics?.auth
      ? "error"
      : diagLoading
        ? "thinking"
        : "hibernated";
  const authSummary = diagnostics?.auth?.ok
    ? diagnostics.auth.expiresInMin != null
      ? `Valid · ${diagnostics.auth.expiresInMin}m`
      : "Valid"
    : diagnostics?.auth
      ? "Error"
      : diagLoading
        ? "Checking…"
        : settings.authProvider === "oauth2"
          ? "OAuth2"
          : "ADC";

  const sshLed: LedTone = diagnostics?.ssh?.usable
    ? "idle"
    : diagnostics
      ? "aborted"
      : diagLoading
        ? "thinking"
        : "hibernated";
  const sshSummary = diagnostics?.ssh?.usable
    ? `${diagnostics.ssh.keys.length} key${diagnostics.ssh.keys.length === 1 ? "" : "s"}`
    : diagnostics
      ? "Setup needed"
      : diagLoading
        ? "Checking…"
        : "Pending";

  const stackLed: LedTone = diagnostics?.pythonVersion
    ? "idle"
    : diagLoading
      ? "thinking"
      : "hibernated";
  const stackSummary = diagnostics?.pythonVersion
    ? `Py ${diagnostics.pythonVersion}`
    : diagLoading
      ? "Checking…"
      : "Pending";

  const authErrText = diagnostics?.auth && !diagnostics.auth.ok ? diagnostics.auth.error : null;
  const lastAuthErr = diagnostics?.auth?.lastAuthError || null;
  const fixHint = diagnostics?.auth && !diagnostics.auth.ok ? diagnostics.auth.fixHint : null;
  const sshWarning = diagnostics?.ssh && !diagnostics.ssh.usable ? diagnostics.ssh.warning : null;
  const hasDiagIssue = Boolean(authErrText || lastAuthErr || fixHint || sshWarning);

  const webUrlClean = webUrlDraft.trim();
  const dlDirClean = dlDirDraft.trim() || "~/Downloads";
  const urlValid = isValidWebUrl(webUrlClean);
  const pathsDirty = webUrlClean !== savedWebUrl.trim() || dlDirClean !== savedDlDir.trim();

  const saveWorkspacePaths = async () => {
    if (!pathsDirty || savingPaths || !urlValid) return;
    setSavingPaths(true);
    try {
      await saveSettings(
        {
          defaultWebUrl: webUrlClean,
          downloadDir: dlDirClean,
        },
        "Workspace defaults saved.",
      );
    } finally {
      setSavingPaths(false);
    }
  };

  const copyDiagnostics = async () => {
    const lines = [
      `Colab Slide Diagnostics`,
      `Auth: ${authSummary} (${settings.authProvider})${diagnostics?.auth?.email ? ` · ${diagnostics.auth.email}` : ""}`,
      `SSH: ${diagnostics?.ssh ? `${diagnostics.ssh.keys.length} key(s), max ${diagnostics.ssh.maxConcurrent}, usable=${diagnostics.ssh.usable}` : "not inspected"}`,
      `Stack: py=${diagnostics?.pythonVersion || "—"}, colab-cli=${diagnostics?.colabCliVersion || "—"}, jkc=${diagnostics?.jkcVersion || "—"}`,
      ...(authErrText ? [`Auth error: ${authErrText}`] : []),
      ...(sshWarning ? [`SSH warning: ${sshWarning}`] : []),
    ];
    const ok = await copyText(lines.join("\n"));
    if (ok) {
      setCopiedDiag(true);
      showToast("Diagnostics copied.");
      window.setTimeout(() => setCopiedDiag(false), 1500);
    }
  };

  return (
    <div class="set-panel">
      {/* 1. ENVIRONMENT */}
      <div class="set-section">
        <div class="set-eyebrow-row">
          <span class="set-eyebrow">Environment</span>
          <div class="row-gap">
            <button
              type="button"
              class="cfg-link-btn"
              onClick={() => setShowDiagDetails((v) => !v)}
              aria-expanded={showDiagDetails}
            >
              <span>Details</span>
              <ChevronIcon size={11} dir={showDiagDetails ? "down" : "right"} />
            </button>
            <Button
              variant="ghost"
              iconOnly
              size="xs"
              class={diagDoneSig.value ? "cs-btn-done" : undefined}
              aria-busy={diagLoading}
              onClick={() => void triggerDiagnosticsRefresh()}
              title="Refresh diagnostics"
              aria-label="Refresh diagnostics"
            >
              {diagDoneSig.value && !diagLoading ? (
                <CheckIcon size={13} class="cs-check-pop" />
              ) : (
                <RefreshIcon size={13} class={diagLoading ? "cs-spin-smooth" : undefined} />
              )}
            </Button>
          </div>
        </div>

        <div class="set-group">
          <div class="env-strip">
            <div class="env-cell" title={diagnostics?.auth?.email || "Google Colab authentication status"}>
              <div class="env-cell-top">
                <StatusLed tone={authLed} size="sm" />
                <span class="env-cell-lbl">Auth</span>
              </div>
              <div class={`env-cell-val${authLed === "error" ? " is-err" : ""}`}>{authSummary}</div>
            </div>
            <div class="env-cell" title={diagnostics?.ssh?.warning || "Local SSH key bridge"}>
              <div class="env-cell-top">
                <StatusLed tone={sshLed} size="sm" />
                <span class="env-cell-lbl">SSH</span>
              </div>
              <div class={`env-cell-val${sshLed === "aborted" ? " is-warn" : ""}`}>{sshSummary}</div>
            </div>
            <div
              class="env-cell"
              title={
                diagnostics
                  ? `Python ${diagnostics.pythonVersion || "—"} · colab-cli ${diagnostics.colabCliVersion || "—"} · jkc ${diagnostics.jkcVersion || "—"}`
                  : "Local worker runtime stack"
              }
            >
              <div class="env-cell-top">
                <StatusLed tone={stackLed} size="sm" />
                <span class="env-cell-lbl">Stack</span>
              </div>
              <div class="env-cell-val">{stackSummary}</div>
            </div>
          </div>

          {hasDiagIssue && (
            <div class="env-alert">
              {authErrText && <div class="diag-alert-line is-err">{authErrText}</div>}
              {lastAuthErr && lastAuthErr !== authErrText && (
                <div class="diag-alert-line is-err">Last error: {lastAuthErr}</div>
              )}
              {fixHint && (
                <div class="diag-alert-line">
                  Fix: <code class="inline-code">{fixHint}</code>
                </div>
              )}
              {sshWarning && <div class="diag-alert-line is-warn">{sshWarning}</div>}
            </div>
          )}

          <Collapse open={showDiagDetails} unmountOnClose>
            <div class="env-details">
              <div class="diag-kv">
                <span class="diag-k">Account</span>
                <span class="diag-v">{diagnostics?.auth?.email || "—"}</span>
              </div>
              <div class="diag-kv">
                <span class="diag-k">SSH pool</span>
                <span class="diag-v">
                  {diagnostics?.ssh
                    ? `${diagnostics.ssh.keys.length} key(s) · max ${diagnostics.ssh.maxConcurrent}`
                    : "Not inspected yet"}
                </span>
              </div>
              <div class="diag-kv">
                <span class="diag-k">Versions</span>
                <span class="diag-v is-code">
                  py {diagnostics?.pythonVersion || "—"} · cli {diagnostics?.colabCliVersion || "—"} · jkc {diagnostics?.jkcVersion || "—"}
                </span>
              </div>
              <div class="env-details-foot">
                <button type="button" class="cfg-link-btn" onClick={() => void copyDiagnostics()}>
                  {copiedDiag ? <CheckIcon size={12} /> : <CopyIcon size={12} />}
                  <span>{copiedDiag ? "Copied" : "Copy summary"}</span>
                </button>
              </div>
            </div>
          </Collapse>
        </div>
      </div>

      {/* 2. CONNECTION & TELEMETRY */}
      <div class="set-section">
        <div class="set-eyebrow-row">
          <span class="set-eyebrow">Connection &amp; Telemetry</span>
        </div>
        <div class="set-group">
          <div class="set-row">
            <div class="set-row-info">
              <span class="set-row-lbl">Auth Provider</span>
              <span class="set-row-desc">Token source for Colab API</span>
            </div>
            <SegmentedTabs
              options={AUTH_OPTIONS}
              value={settings.authProvider}
              ariaLabel="Auth provider"
              class="cfg-seg"
              onChange={(val) => void saveSettings({ authProvider: val })}
            />
          </div>

          <div class="set-row">
            <div class="set-row-info">
              <span class="set-row-lbl">Telemetry Probe</span>
              <span class="set-row-desc">GPU, RAM &amp; disk sampling</span>
            </div>
            <div class="set-select">
              <CustomSelect
                options={PROBE_INTERVAL_OPTIONS}
                value={String(settings.probeIntervalSec)}
                ariaLabel="Probe interval"
                align="end"
                onChange={(val) => void saveSettings({ probeIntervalSec: Number(val) as ProbeIntervalSec })}
              />
            </div>
          </div>

          <div class="set-row">
            <div class="set-row-info">
              <span class="set-row-lbl">Prefer SSH Tunnel</span>
              <span class="set-row-desc">Sample VM without busy-kernel conflict</span>
            </div>
            <ToggleSwitch
              checked={settings.preferSshProbe}
              ariaLabel="Prefer SSH tunnel over kernel probe"
              onChange={(checked) => void saveSettings({ preferSshProbe: checked })}
            />
          </div>
        </div>
      </div>

      {/* 3. CCU GUARD */}
      <div ref={guardRef} class="set-section">
        <div class="set-eyebrow-row">
          <span class="set-eyebrow">CCU Guard</span>
        </div>
        <div class={`set-group${guardHighlight ? " is-highlighted" : ""}`}>
          <div class="set-row">
            <div class="set-row-info">
              <span class="set-row-lbl">Low Balance Warning</span>
              <span class="set-row-desc">Highlight balance below threshold</span>
            </div>
            <UnitNumberInput
              value={settings.lowCcuWarnThreshold}
              unit="CCU"
              min={0}
              step={1}
              ariaLabel="CCU warning threshold"
              onCommit={(val) => void saveSettings({ lowCcuWarnThreshold: val })}
            />
          </div>

          <div class="set-row">
            <div class="set-row-info">
              <span class="set-row-lbl">Auto-Stop Active VMs</span>
              <span class="set-row-desc">Shut down runtimes on critical balance</span>
            </div>
            <ToggleSwitch
              checked={settings.lowCcuAutoStopEnabled}
              ariaLabel="Auto-stop active VMs on critical CCU balance"
              onChange={(checked) => void saveSettings({ lowCcuAutoStopEnabled: checked })}
            />
          </div>

          <div class={`set-row${settings.lowCcuAutoStopEnabled ? "" : " is-dim"}`}>
            <div class="set-row-info">
              <span class="set-row-lbl">Auto-Stop Threshold</span>
              <span class="set-row-desc">Trigger termination at or below</span>
            </div>
            <UnitNumberInput
              value={settings.lowCcuAutoStopThreshold}
              unit="CCU"
              min={0}
              step={0.5}
              dim={!settings.lowCcuAutoStopEnabled}
              disabled={!settings.lowCcuAutoStopEnabled}
              ariaLabel="CCU auto-stop threshold"
              onCommit={(val) => void saveSettings({ lowCcuAutoStopThreshold: val })}
            />
          </div>
        </div>
      </div>

      {/* 4. KEEP-ALIVE DEFAULTS */}
      <div class="set-section">
        <div class="set-eyebrow-row">
          <span class="set-eyebrow">Keep-Alive Defaults</span>
        </div>
        <div class="set-group">
          <div class="set-row">
            <div class="set-row-info">
              <span class="set-row-lbl">Default Channel</span>
              <span class="set-row-desc">Heartbeat transport for new sessions</span>
            </div>
            <SegmentedTabs
              options={KEEPALIVE_MODE_OPTIONS}
              value={settings.defaultKeepAliveMode}
              ariaLabel="Default keep-alive mode"
              class="cfg-seg"
              onChange={(val) => void saveSettings({ defaultKeepAliveMode: val })}
            />
          </div>

          <div class="set-row">
            <div class="set-row-info">
              <span class="set-row-lbl">Heartbeat Interval</span>
              <span class="set-row-desc">Minutes between keep-alive pings</span>
            </div>
            <UnitNumberInput
              value={settings.defaultKeepAliveIntervalMin}
              unit="min"
              min={2}
              max={30}
              step={1}
              integer
              ariaLabel="Default keep-alive interval in minutes"
              onCommit={(val) => void saveSettings({ defaultKeepAliveIntervalMin: val })}
            />
          </div>

          <div class="set-row">
            <div class="set-row-info">
              <span class="set-row-lbl">Max Duration</span>
              <span class="set-row-desc">Auto-expire safety cap</span>
            </div>
            <UnitNumberInput
              value={settings.defaultKeepAliveMaxHours}
              unit="h"
              min={0.5}
              max={24}
              step={0.5}
              ariaLabel="Default keep-alive max duration in hours"
              onCommit={(val) => void saveSettings({ defaultKeepAliveMaxHours: val })}
            />
          </div>
        </div>
      </div>

      {/* 5. WORKSPACE DEFAULTS */}
      <div class="set-section">
        <div class="set-eyebrow-row">
          <span class="set-eyebrow">Workspace Defaults</span>
          {pathsDirty && <span class="set-dirty-pill">Unsaved</span>}
        </div>
        <div class="set-group">
          <label class="set-field-row">
            <span class="set-field-lbl">Default Colab URL</span>
            <input
              class={`input xs set-text-in${!urlValid ? " is-invalid" : ""}`}
              placeholder="https://colab.research.google.com/drive/..."
              value={webUrlDraft}
              onInput={(e) => setWebUrlDraft((e.target as HTMLInputElement).value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void saveWorkspacePaths();
              }}
            />
            {!urlValid && <span class="set-field-err">Enter a valid http:// or https:// URL</span>}
          </label>

          <label class="set-field-row">
            <span class="set-field-lbl">Download Directory</span>
            <input
              class="input xs set-text-in is-path"
              placeholder="~/Downloads"
              value={dlDirDraft}
              onInput={(e) => setDlDirDraft((e.target as HTMLInputElement).value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void saveWorkspacePaths();
              }}
            />
          </label>

          <div class="set-foot-row">
            <span class="set-foot-status">
              <span class={`set-status-dot${pathsDirty ? " is-dirty" : ""}`} aria-hidden="true" />
              <span>{pathsDirty ? "Press Enter or save to apply" : "Synced with local config"}</span>
            </span>
            <div class="row-gap">
              {pathsDirty && (
                <Button
                  variant="ghost"
                  size="xs"
                  onClick={() => {
                    setWebUrlDraft(savedWebUrl);
                    setDlDirDraft(savedDlDir);
                  }}
                >
                  Reset
                </Button>
              )}
              <Button
                variant={pathsDirty ? "primary" : "subtle"}
                size="xs"
                class="set-save-btn"
                disabled={!pathsDirty || !urlValid || savingPaths}
                onClick={() => void saveWorkspacePaths()}
              >
                {savingPaths ? "Saving…" : "Save"}
              </Button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
