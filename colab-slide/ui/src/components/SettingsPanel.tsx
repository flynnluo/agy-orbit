import { Button, CustomSelect } from "../kit";
import { useEffect } from "preact/hooks";
import { CheckIcon, ChevronIcon, RefreshIcon } from "../icons";
import {
  diagDoneSig,
  diagRefreshingSig,
  overviewSig,
  refreshDiagnostics,
  saveSettings,
  settingsOpenSectionsSig,
  settingsSectionSig,
  triggerDiagnosticsRefresh,
  type SettingsSectionKey,
} from "../state";
import type { ProbeIntervalSec } from "../types";

const AUTH_OPTIONS = [
  { value: "oauth2", label: "OAuth2" },
  { value: "adc", label: "ADC" },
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
  { value: "kernel", label: "Kernel (pass)" },
  { value: "ssh", label: "SSH (true)" },
] as const;

interface CfgRow {
  key: SettingsSectionKey;
  title: string;
  value: string;
  mono?: boolean;
  led: "ok" | "warn" | "err" | "idle";
}

export function SettingsPanel() {
  const ov = overviewSig.value;
  const openSections = settingsOpenSectionsSig.value;
  const requestedSection = settingsSectionSig.value;

  useEffect(() => {
    if (requestedSection !== null) {
      const next = new Set(settingsOpenSectionsSig.value);
      next.add(requestedSection);
      settingsOpenSectionsSig.value = next;
      settingsSectionSig.value = null;
    }
  }, [requestedSection]);

  if (!ov) return null;
  const { settings, diagnostics } = ov;

  const toggle = (k: SettingsSectionKey) => {
    const next = new Set(settingsOpenSectionsSig.value);
    if (next.has(k)) next.delete(k);
    else next.add(k);
    settingsOpenSectionsSig.value = next;
    if (!diagnostics && (k === "auth" || k === "ssh" || k === "stack")) {
      void refreshDiagnostics(true).catch(() => {});
    }
  };

  const probeLabel = settings.probeIntervalSec
    ? settings.probeIntervalSec >= 60 && settings.probeIntervalSec % 60 === 0
      ? `${settings.probeIntervalSec / 60}m`
      : `${settings.probeIntervalSec}s`
    : "Off";

  const connRows: CfgRow[] = [
    {
      key: "auth",
      title: "Auth & API",
      value: settings.authProvider === "oauth2" ? "OAuth2" : "ADC",
      led: diagnostics?.auth?.ok ? "ok" : diagnostics?.auth ? "err" : "idle",
    },
    {
      key: "ssh",
      title: "SSH Bridge",
      value: diagnostics?.ssh?.usable ? "Ready" : diagnostics ? "Setup" : "Check",
      led: diagnostics?.ssh?.usable ? "ok" : diagnostics ? "warn" : "idle",
    },
    {
      key: "stack",
      title: "Runtime",
      value: diagnostics?.pythonVersion ? `Py ${diagnostics.pythonVersion}` : "Inspect",
      mono: Boolean(diagnostics?.pythonVersion),
      led: diagnostics?.pythonVersion ? "ok" : "idle",
    },
  ];

  const autoRows: CfgRow[] = [
    {
      key: "probe",
      title: "VM Probe",
      value: probeLabel,
      mono: settings.probeIntervalSec > 0,
      led: settings.probeIntervalSec ? "ok" : "idle",
    },
    {
      key: "guard",
      title: "CCU Guard",
      value: settings.lowCcuAutoStopEnabled ? `Auto ≤${settings.lowCcuAutoStopThreshold}` : "Warn only",
      led: settings.lowCcuAutoStopEnabled ? "ok" : "warn",
    },
    {
      key: "keepalive",
      title: "Keep-Alive",
      value: `${settings.defaultKeepAliveMode === "kernel" ? "Kernel" : "SSH"} · ${settings.defaultKeepAliveIntervalMin}m`,
      led: "ok",
    },
  ];

  const diagBusy = diagRefreshingSig.value;
  const triggerDiag = () => {
    void triggerDiagnosticsRefresh();
  };

  const renderDetail = (key: SettingsSectionKey) => {
    if (key === "auth") {
      return (
        <div class="cfg-drawer">
          <div class="field-row">
            <label>Provider</label>
            <CustomSelect
              options={AUTH_OPTIONS}
              value={settings.authProvider}
              ariaLabel="Auth provider"
              onChange={(val) => void saveSettings({ authProvider: val })}
            />
            <Button variant="subtle" size="sm" class="cfg-btn" disabled={diagBusy} onClick={triggerDiag}>Re-check</Button>
          </div>
          {diagnostics?.auth && (
            <div class="muted-note mono-meta">
              {diagnostics.auth.ok ? `OK · ${diagnostics.auth.email || ""} (${diagnostics.auth.expiresInMin ?? "?"}m)` : diagnostics.auth.error}
            </div>
          )}
          {diagnostics?.auth?.lastAuthError && (
            <div class="muted-note err-text mono-meta">Last auth error: {diagnostics.auth.lastAuthError}</div>
          )}
          {diagnostics?.auth && !diagnostics.auth.ok && diagnostics.auth.fixHint && (
            <div class="muted-note mono-meta">Fix: {diagnostics.auth.fixHint}</div>
          )}
        </div>
      );
    }
    if (key === "ssh") {
      return (
        <div class="cfg-drawer">
          <div class="muted-note">
            {diagnostics?.ssh?.usable
              ? `Ready · ${diagnostics.ssh.keys.length} key(s) · max ${diagnostics.ssh.maxConcurrent}`
              : diagnostics?.ssh?.warning || "Click Re-check to inspect ~/.ssh/ keys."}
          </div>
          <div>
            <Button variant="subtle" size="sm" class="cfg-btn" disabled={diagBusy} onClick={triggerDiag}>Re-check</Button>
          </div>
        </div>
      );
    }
    if (key === "stack") {
      return (
        <div class="cfg-drawer">
          <div class="muted-note mono-meta">
            Python {diagnostics?.pythonVersion || "—"} · colab-cli {diagnostics?.colabCliVersion || "—"} · jkc {diagnostics?.jkcVersion || "—"}
          </div>
          {diagnostics?.auth?.lastAuthError && (
            <div class="muted-note err-text mono-meta">Last auth error: {diagnostics.auth.lastAuthError}</div>
          )}
          {diagnostics?.auth && !diagnostics.auth.ok && diagnostics.auth.fixHint && (
            <div class="muted-note mono-meta">Fix: {diagnostics.auth.fixHint}</div>
          )}
          <div>
            <Button variant="subtle" size="sm" class="cfg-btn" disabled={diagBusy} onClick={triggerDiag}>Re-check</Button>
          </div>
        </div>
      );
    }
    if (key === "probe") {
      return (
        <div class="cfg-drawer">
          <div class="field-row">
            <label>Interval</label>
            <CustomSelect
              options={PROBE_INTERVAL_OPTIONS}
              value={String(settings.probeIntervalSec)}
              ariaLabel="Probe interval"
              onChange={(val) => void saveSettings({ probeIntervalSec: Number(val) as ProbeIntervalSec })}
            />
            <label class="check-lbl">
              <input
                type="checkbox"
                checked={settings.preferSshProbe}
                onChange={(e) => void saveSettings({ preferSshProbe: (e.target as HTMLInputElement).checked })}
              />
              SSH-first
            </label>
          </div>
        </div>
      );
    }
    if (key === "guard") {
      return (
        <div class="cfg-drawer">
          <div class="field-row">
            <label>Warn &lt;</label>
            <input
              type="number"
              class="input xs num"
              min={0}
              step={1}
              value={settings.lowCcuWarnThreshold}
              onChange={(e) => {
                const raw = (e.target as HTMLInputElement).value.trim();
                if (!raw) return;
                const val = Number(raw);
                if (Number.isFinite(val) && val >= 0) void saveSettings({ lowCcuWarnThreshold: val });
              }}
            />
            <label class="check-lbl">
              <input
                type="checkbox"
                checked={settings.lowCcuAutoStopEnabled}
                onChange={(e) => void saveSettings({ lowCcuAutoStopEnabled: (e.target as HTMLInputElement).checked })}
              />
              Auto-stop ≤
            </label>
            <input
              type="number"
              class="input xs num"
              min={0}
              step={0.5}
              value={settings.lowCcuAutoStopThreshold}
              onChange={(e) => {
                const raw = (e.target as HTMLInputElement).value.trim();
                if (!raw) return;
                const val = Number(raw);
                if (Number.isFinite(val) && val >= 0) void saveSettings({ lowCcuAutoStopThreshold: val });
              }}
            />
          </div>
        </div>
      );
    }
    return (
      <div class="cfg-drawer">
        <div class="field-row">
          <CustomSelect
            options={KEEPALIVE_MODE_OPTIONS}
            value={settings.defaultKeepAliveMode}
            ariaLabel="Default keep-alive mode"
            onChange={(val) => void saveSettings({ defaultKeepAliveMode: val })}
          />
          <input
            type="number"
            class="input xs num"
            min={2}
            max={30}
            value={settings.defaultKeepAliveIntervalMin}
            onChange={(e) => {
              const raw = (e.target as HTMLInputElement).value.trim();
              if (!raw) return;
              const val = Number(raw);
              if (Number.isFinite(val)) void saveSettings({ defaultKeepAliveIntervalMin: Math.min(30, Math.max(2, Math.round(val))) });
            }}
          />
          <span class="muted">min</span>
          <input
            type="number"
            class="input xs num"
            min={0.5}
            max={24}
            step={0.5}
            value={settings.defaultKeepAliveMaxHours}
            onChange={(e) => {
              const raw = (e.target as HTMLInputElement).value.trim();
              if (!raw) return;
              const val = Number(raw);
              if (Number.isFinite(val)) void saveSettings({ defaultKeepAliveMaxHours: Math.min(24, Math.max(0.5, val)) });
            }}
          />
          <span class="muted">h max</span>
        </div>
      </div>
    );
  };

  const renderGroup = (rows: CfgRow[]) => (
    <div class="cfg-list">
      {rows.map((r) => {
        const open = openSections.has(r.key);
        return (
          <div key={r.key} class={`cfg-item${open ? " open" : ""}`}>
            <button
              type="button"
              class={`cfg-row ${open ? "active" : ""}`}
              onClick={() => toggle(r.key)}
              aria-expanded={open}
            >
              <span class="cfg-row-left">
                <span class={`led ${r.led}`} />
                <span class="cfg-row-title">{r.title}</span>
              </span>
              <span class="cfg-row-right">
                <span class={`cfg-row-val ${r.mono ? "is-mono" : ""}`}>{r.value}</span>
                <span class="cfg-chev" aria-hidden="true">
                  <ChevronIcon size={11} dir={open ? "down" : "right"} />
                </span>
              </span>
            </button>
            {open && renderDetail(r.key)}
          </div>
        );
      })}
    </div>
  );

  return (
    <div class="panel-body">
      <section class="card">
        <div class="card-head">
          <span>Connections &amp; Diagnostics</span>
          <Button
            variant="subtle"
            iconOnly
            size="sm"
            class={diagDoneSig.value ? "orbit-btn-done" : undefined}
            aria-busy={diagRefreshingSig.value}
            onClick={() => void triggerDiagnosticsRefresh()}
            title="Refresh diagnostics"
            aria-label="Refresh diagnostics"
          >
            {diagDoneSig.value && !diagRefreshingSig.value ? (
              <CheckIcon size={13} class="orbit-check-pop" />
            ) : (
              <RefreshIcon size={13} class={diagRefreshingSig.value ? "orbit-spin-smooth" : undefined} />
            )}
          </Button>
        </div>
        {renderGroup(connRows)}
      </section>

      <section class="card">
        <div class="card-head">
          <span>Automation &amp; Guards</span>
        </div>
        {renderGroup(autoRows)}
      </section>
    </div>
  );
}
