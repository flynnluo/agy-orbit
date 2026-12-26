import { Button, CustomSelect } from "../kit";
import { useEffect, useState } from "preact/hooks";
import { CheckIcon, ChevronIcon, FlatCheckbox, RefreshIcon } from "../icons";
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
  const [webUrlDraft, setWebUrlDraft] = useState(ov?.settings.defaultWebUrl || "");
  const [dlDirDraft, setDlDirDraft] = useState(ov?.settings.downloadDir || "~/Downloads");

  useEffect(() => {
    setWebUrlDraft(ov?.settings.defaultWebUrl || "");
  }, [ov?.settings.defaultWebUrl]);

  useEffect(() => {
    setDlDirDraft(ov?.settings.downloadDir || "~/Downloads");
  }, [ov?.settings.downloadDir]);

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
      title: "Awake (Keep-Alive)",
      value: `${settings.defaultKeepAliveMode === "kernel" ? "Kernel" : "SSH"} · ${settings.defaultKeepAliveIntervalMin}m`,
      led: "ok",
    },
  ];

  const renderDetail = (key: SettingsSectionKey) => {
    if (key === "auth") {
      return (
        <div class="cfg-drawer">
          <div class="field-row">
            <label class="muted xs-txt">Provider</label>
            <CustomSelect
              options={AUTH_OPTIONS}
              value={settings.authProvider}
              ariaLabel="Auth provider"
              onChange={(val) => void saveSettings({ authProvider: val })}
            />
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
              : diagnostics?.ssh?.warning || "Click refresh above to inspect ~/.ssh/ keys."}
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
        </div>
      );
    }
    if (key === "probe") {
      return (
        <div class="cfg-drawer">
          <div class="row-between">
            <span class="row-gap">
              <label class="muted xs-txt">Interval</label>
              <CustomSelect
                options={PROBE_INTERVAL_OPTIONS}
                value={String(settings.probeIntervalSec)}
                ariaLabel="Probe interval"
                onChange={(val) => void saveSettings({ probeIntervalSec: Number(val) as ProbeIntervalSec })}
              />
            </span>
            <FlatCheckbox
              checked={settings.preferSshProbe}
              onChange={(checked) => void saveSettings({ preferSshProbe: checked })}
            >
              SSH-first
            </FlatCheckbox>
          </div>
        </div>
      );
    }
    if (key === "guard") {
      return (
        <div class="cfg-drawer">
          <div class="guard-grid">
            <div class="guard-row">
              <span>Warn below</span>
              <span class="row-gap">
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
                <span class="muted xs-txt">CCU</span>
              </span>
            </div>
            <div class="guard-row">
              <FlatCheckbox
                checked={settings.lowCcuAutoStopEnabled}
                onChange={(checked) => void saveSettings({ lowCcuAutoStopEnabled: checked })}
              >
                Auto-stop at or below
              </FlatCheckbox>
              <span class="row-gap">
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
                <span class="muted xs-txt">CCU</span>
              </span>
            </div>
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
          <span class="muted xs-txt">min</span>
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
          <span class="muted xs-txt">h max</span>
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
                  <ChevronIcon size={12} dir={open ? "down" : "right"} />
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
              <CheckIcon size={14} class="orbit-check-pop" />
            ) : (
              <RefreshIcon size={14} class={diagRefreshingSig.value ? "orbit-spin-smooth" : undefined} />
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

      <section class="card">
        <div class="card-head">
          <span>Workspace &amp; Defaults</span>
        </div>
        <div class="cfg-form-grid">
          <div class="cfg-inline-row">
            <label class="cfg-inline-lbl">Web URL</label>
            <input
              class="input xs grow"
              placeholder="https://colab.research.google.com/drive/..."
              value={webUrlDraft}
              onInput={(e) => setWebUrlDraft((e.target as HTMLInputElement).value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void saveSettings({ defaultWebUrl: webUrlDraft.trim() }, "Default Web URL saved.");
              }}
            />
            <Button
              variant="subtle"
              size="sm"
              class="cfg-btn"
              onClick={() => void saveSettings({ defaultWebUrl: webUrlDraft.trim() }, "Default Web URL saved.")}
            >
              Save
            </Button>
          </div>
          <div class="cfg-inline-row">
            <label class="cfg-inline-lbl">Downloads</label>
            <input
              class="input xs grow"
              placeholder="~/Downloads"
              value={dlDirDraft}
              onInput={(e) => setDlDirDraft((e.target as HTMLInputElement).value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void saveSettings({ downloadDir: dlDirDraft.trim() || "~/Downloads" }, "Download folder saved.");
              }}
            />
            <Button
              variant="subtle"
              size="sm"
              class="cfg-btn"
              onClick={() => void saveSettings({ downloadDir: dlDirDraft.trim() || "~/Downloads" }, "Download folder saved.")}
            >
              Save
            </Button>
          </div>
        </div>
      </section>
    </div>
  );
}
