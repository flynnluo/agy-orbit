import { Button, SegmentedTabs } from "../kit";
import { useState } from "preact/hooks";
import { openLink } from "../bridge";
import {
  buildCatalogEntries,
  candidateKey,
  candidateKind,
  displayCandidateLabel,
  fmtAttemptShort,
  fmtCountdown,
  isActiveQueue,
  isCandidateIneligible,
  isWarnCandidate,
  queueCandStatusMeta,
  sessionCatalogKey,
  type HwFilter,
} from "../format";
import {
  ArrowDownIcon,
  ArrowUpIcon,
  ChevronIcon,
  CloseIcon,
  ExternalIcon,
  PlusIcon,
  RefreshIcon,
} from "../icons";
import {
  callUiAction,
  deleteProfile,
  launchProfile,
  loadOverview,
  nowTickSig,
  overviewSig,
  qCandidatesSig,
  qMaxWaitMinSig,
  qModeSig,
  qNameSig,
  qPollSecSig,
  refreshingSig,
  selectSession,
  showToast,
  upsertProfile,
} from "../state";
import { HIGH_MEM_ONLY, type HeadlessJob, type QueueMode, type QueueTask, type SlideProfile } from "../types";

const JOB_STAGES = [
  { id: "queued", label: "queue" },
  { id: "provisioning", label: "alloc" },
  { id: "uploading", label: "up" },
  { id: "executing", label: "exec" },
  { id: "downloading", label: "dl" },
  { id: "stopping", label: "stop" },
] as const;

const MODE_OPTIONS = [
  { value: "fallback" as QueueMode, label: "Fallback" },
  { value: "queue" as QueueMode, label: "Queue" },
] as const;

function JobPipeline({ job }: { job: HeadlessJob }) {
  const curIdx = JOB_STAGES.findIndex((st) => st.id === job.status);
  const done = job.status === "completed";
  return (
    <div class="job-pipe">
      {JOB_STAGES.map((st, idx) => {
        const cls = done || curIdx > idx ? "done" : curIdx === idx ? "active" : "";
        return (
          <span key={st.id} class={`pipe-step ${cls}`}>
            {st.label}
          </span>
        );
      })}
    </div>
  );
}

function QueueCountdown({ nextAttemptAt }: { nextAttemptAt: number }) {
  return <> · next {fmtCountdown(nextAttemptAt, nowTickSig.value)}</>;
}

export function LaunchPanel() {
  const ov = overviewSig.value;
  const activeQueues = (ov?.queues || []).filter(isActiveQueue);
  const finishedQueues = (ov?.queues || []).filter((q) => !isActiveQueue(q)).slice(0, 6);
  const orphans = ov?.orphans || [];

  const [hwFilter, setHwFilter] = useState<HwFilter>("all");
  const [showIneligible, setShowIneligible] = useState(false);
  const [showJobForm, setShowJobForm] = useState(false);
  const [showProfileForm, setShowProfileForm] = useState(false);
  const [showHistory, setShowHistory] = useState(false);
  const [showCliQueue, setShowCliQueue] = useState(activeQueues.length > 0);

  const [profName, setProfName] = useState("");
  const [profDesc, setProfDesc] = useState("");
  const [profScript, setProfScript] = useState("");
  const [profKa, setProfKa] = useState(false);

  const [jobScript, setJobScript] = useState("");
  const [jobArgs, setJobArgs] = useState("");
  const [jobKeep, setJobKeep] = useState(false);

  const cands = qCandidatesSig.value;
  const catalog = buildCatalogEntries(ov);
  const queuedKeys = new Set(cands.map(candidateKey));

  const liveCountByKey = new Map<string, number>();
  for (const s of ov?.sessions || []) {
    const k = sessionCatalogKey(s);
    liveCountByKey.set(k, (liveCountByKey.get(k) || 0) + 1);
  }
  const tryingKeys = new Set<string>();
  const warnKeys = new Set<string>();
  for (const q of activeQueues) {
    for (const c of q.candidates) {
      const k = candidateKey(c.candidate);
      if (c.status === "trying") tryingKeys.add(k);
      else if (isWarnCandidate(c)) warnKeys.add(k);
    }
  }
  const lastByKey = new Map<string, { label: string; tone: ReturnType<typeof fmtAttemptShort>["tone"]; title: string }>();
  for (const q of finishedQueues) {
    for (const c of q.candidates) {
      if (!c.attempts && c.status === "pending") continue;
      const k = candidateKey(c.candidate);
      if (lastByKey.has(k)) continue;
      const short = fmtAttemptShort(c.status, c.httpStatus, c.durationMs);
      lastByKey.set(k, { ...short, title: c.lastError || `Last run (${q.name}): ${short.label}` });
    }
  }

  const toggleCand = (kind: "gpu" | "tpu" | "cpu", val: string) => {
    const key = kind === "tpu" ? `tpu:${val.toLowerCase()}` : kind === "cpu" ? "cpu:CPU" : `gpu:${val.toUpperCase()}`;
    if (cands.some((c) => candidateKey(c) === key)) {
      qCandidatesSig.value = cands.filter((c) => candidateKey(c) !== key);
    } else {
      qCandidatesSig.value = [...cands, kind === "tpu" ? { tpu: val } : kind === "cpu" ? { cpu: true } : { gpu: val }];
    }
  };

  const moveCand = (idx: number, delta: number) => {
    const tgt = idx + delta;
    if (tgt < 0 || tgt >= cands.length) return;
    const next = [...cands];
    const [it] = next.splice(idx, 1);
    next.splice(tgt, 0, it);
    qCandidatesSig.value = next;
  };

  const toggleHm = (idx: number) => {
    qCandidatesSig.value = cands.map((c, i) => (i === idx ? { ...c, highMem: !c.highMem } : c));
  };

  const adoptOrphan = async (endpoint: string) => {
    try {
      await callUiAction("adopt_orphan", { endpoint });
      showToast(`Adopted ${endpoint.slice(0, 12)}…`);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const submitQueue = async () => {
    if (cands.length === 0) {
      showToast("Add at least one candidate hardware.");
      return;
    }
    try {
      await callUiAction("queue_create", {
        name: qNameSig.value.trim() || undefined,
        candidates: cands,
        mode: qModeSig.value,
        pollIntervalSec: qPollSecSig.value,
        maxWaitMin: qMaxWaitMinSig.value,
      });
      setShowCliQueue(true);
      showToast(`Started ${qModeSig.value} queue.`);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const saveCurrentProfile = async () => {
    if (!profName.trim()) {
      showToast("Profile name is required.");
      return;
    }
    try {
      await upsertProfile({
        name: profName.trim(),
        description: profDesc.trim(),
        candidates: cands,
        mode: qModeSig.value,
        pollIntervalSec: qPollSecSig.value,
        maxWaitMin: qMaxWaitMinSig.value,
        startupScript: profScript.trim() || null,
        keepAlive: {
          enabled: profKa,
          mode: ov?.settings.defaultKeepAliveMode || "kernel",
          intervalMin: ov?.settings.defaultKeepAliveIntervalMin || 10,
          maxHours: ov?.settings.defaultKeepAliveMaxHours || 4,
          stopOnExpire: false,
        },
      });
      setProfName("");
      setProfDesc("");
      setProfScript("");
      setShowProfileForm(false);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const applyProfileToBuilder = (p: SlideProfile) => {
    qCandidatesSig.value = p.candidates;
    qModeSig.value = p.mode;
    qPollSecSig.value = p.pollIntervalSec;
    qMaxWaitMinSig.value = p.maxWaitMin;
    setShowCliQueue(true);
    showToast(`Loaded '${p.name}' into CLI queue.`);
  };

  const submitJob = async () => {
    if (!jobScript.trim()) {
      showToast("Enter local script (.py/.ipynb) path.");
      return;
    }
    try {
      await callUiAction("job_create", {
        scriptPath: jobScript.trim(),
        args: jobArgs.trim() ? jobArgs.trim().split(/\s+/) : [],
        candidates: cands,
        queueMode: qModeSig.value,
        pollIntervalSec: qPollSecSig.value,
        maxWaitMin: qMaxWaitMinSig.value,
        keep: jobKeep,
      });
      setJobScript("");
      setJobArgs("");
      setShowJobForm(false);
      showToast("Headless batch job started.");
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const available = catalog.filter((e) => !queuedKeys.has(`${e.kind}:${e.value}`) && (hwFilter === "all" || e.kind === hwFilter));
  const availEligible = available.filter((e) => e.eligible);
  const availIneligible = available.filter((e) => !e.eligible);
  const ledClass = (key: string) =>
    liveCountByKey.has(key) ? "ok" : tryingKeys.has(key) ? "busy" : warnKeys.has(key) ? "warn" : "idle";

  const renderActiveStrip = (q: QueueTask) => {
    const unwinding = q.cancellingInFlight;
    return (
      <div key={q.queueId} class="active-q-strip">
        <div class="row-between">
          <span class="q-meta">
            <b style={{ color: "var(--agy-fg)" }}>{q.name}</b> · {q.mode} · r{q.round}
            {q.nextAttemptAt ? <QueueCountdown nextAttemptAt={q.nextAttemptAt} /> : null}
          </span>
          <span class="row-gap">
            {q.status === "paused_412" && (
              <Button variant="primary" size="xs" onClick={() => void callUiAction("queue_resume", { queueId: q.queueId })}>
                Resume
              </Button>
            )}
            <Button
              variant="ghost"
              size="xs"
              tone="danger"
              disabled={Boolean(unwinding)}
              onClick={() => void callUiAction("queue_cancel", { queueId: q.queueId })}
            >
              {unwinding ? "Cancelling…" : "Cancel"}
            </Button>
          </span>
        </div>
        <div class="cand-tags">
          {q.candidates.map((c) => {
            const meta = queueCandStatusMeta(c.status, c.httpStatus);
            return (
              <span key={c.label} class={`code-tag tone-${meta.tone}`}>
                {c.label} · {meta.label}
              </span>
            );
          })}
        </div>
        {q.error && <div class="muted-note err-text">{q.error}</div>}
      </div>
    );
  };

  const renderAvailRow = (e: (typeof available)[number]) => {
    const key = `${e.kind}:${e.value}`;
    return (
      <button key={key} class={`hw-row avail ${e.eligible ? "" : "inelig"}`} onClick={() => toggleCand(e.kind, e.value)}>
        <span class={`led ${ledClass(key)}`} />
        <span class="hw-name">{e.label}</span>
        <span class="hw-detail" title={e.detail}>{e.detail}</span>
        <span class="hw-add" aria-hidden="true">
          <PlusIcon size={12} />
        </span>
      </button>
    );
  };

  const activeJobs = (ov?.jobs || []).filter((j) => !["completed", "failed", "cancelled"].includes(j.status));
  const profiles = ov?.profiles || [];
  const cliOpen = showCliQueue;

  return (
    <div class="panel-body">
      <section class="card">
        <div class="card-head">
          <span>Web Launch &amp; Adopt</span>
          <span class="code-tag tone-ok">Recommended</span>
        </div>
        <div class="muted-note">
          Colab CLI currently has lower GPU priority than the browser. Allocate on Colab Web, then sync &amp; adopt here.
        </div>
        <div class="launch-actions">
          <Button variant="primary" size="sm" class="launch-web-btn" onClick={() => void openLink("https://colab.research.google.com/")}>
            <span>Open Colab Web</span>
            <ExternalIcon size={12} />
          </Button>
          <Button variant="subtle" size="sm" class="launch-sync-btn" aria-busy={refreshingSig.value} onClick={() => void loadOverview(true, true)}>
            <RefreshIcon size={12} class={refreshingSig.value ? "orbit-spin-smooth" : undefined} />
            <span>Sync</span>
          </Button>
        </div>

        {orphans.length > 0 ? (
          <div class="hw-list">
            <div class="hw-section-lbl">DETECTED TO ADOPT · {orphans.length}</div>
            {orphans.map((o) => (
              <div key={o.endpoint} class="orphan-row">
                <div class="row-gap" style={{ minWidth: 0 }}>
                  <span class="led warn" />
                  <span class="hw-name">{o.hardwareLabel}</span>
                  <span class="hw-detail">{o.endpoint}</span>
                </div>
                <Button variant="primary" size="xs" onClick={() => void adoptOrphan(o.endpoint)}>Adopt</Button>
              </div>
            ))}
          </div>
        ) : (
          <div class="muted-note">No unassigned browser runtimes detected yet.</div>
        )}
      </section>

      <section class="card">
        <div class="card-head">
          <span>Headless Batch Jobs · <span class="tabular">{activeJobs.length}</span></span>
          <Button variant="subtle" size="xs" class="card-head-btn" onClick={() => setShowJobForm(!showJobForm)}>
            {showJobForm ? (
              <span>Close</span>
            ) : (
              <>
                <PlusIcon size={11} />
                <span>New Job</span>
              </>
            )}
          </Button>
        </div>
        {showJobForm && (
          <div class="mini-form">
            <input class="input xs" placeholder="Local .py or .ipynb path" value={jobScript} onInput={(e) => setJobScript((e.target as HTMLInputElement).value)} />
            <input class="input xs" placeholder="Script args (optional)" value={jobArgs} onInput={(e) => setJobArgs((e.target as HTMLInputElement).value)} />
            <div class="row-between">
              <label class="check-lbl">
                <input type="checkbox" checked={jobKeep} onChange={(e) => setJobKeep((e.target as HTMLInputElement).checked)} />
                Keep VM after finish
              </label>
              <Button variant="primary" size="sm" onClick={() => void submitJob()}>Run Headless</Button>
            </div>
          </div>
        )}
        {activeJobs.length === 0 && !showJobForm && (
          <div class="muted-note">No running batch jobs.</div>
        )}
        {activeJobs.map((j) => (
          <div key={j.jobId} class="job-card">
            <div class="row-between">
              <span><b>{j.jobId}</b> <span class="muted">{j.scriptPath.split("/").pop()}</span></span>
              <Button variant="ghost" size="xs" tone="danger" onClick={() => void callUiAction("job_cancel", { jobId: j.jobId })}>Cancel</Button>
            </div>
            <JobPipeline job={j} />
          </div>
        ))}
      </section>

      <section class="card">
        <div class="card-head">
          <span>Profiles · <span class="tabular">{profiles.length}</span></span>
          <Button variant="subtle" size="xs" class="card-head-btn" onClick={() => setShowProfileForm(!showProfileForm)}>
            {showProfileForm ? (
              <span>Close</span>
            ) : (
              <>
                <PlusIcon size={11} />
                <span>Save Current</span>
              </>
            )}
          </Button>
        </div>
        {showProfileForm && (
          <div class="mini-form">
            <input class="input xs" placeholder="Profile name (e.g. train-a100)" value={profName} onInput={(e) => setProfName((e.target as HTMLInputElement).value)} />
            <input class="input xs" placeholder="Description (optional)" value={profDesc} onInput={(e) => setProfDesc((e.target as HTMLInputElement).value)} />
            <input class="input xs" placeholder="Startup .py/.ipynb path (optional)" value={profScript} onInput={(e) => setProfScript((e.target as HTMLInputElement).value)} />
            <div class="row-between">
              <label class="check-lbl">
                <input type="checkbox" checked={profKa} onChange={(e) => setProfKa((e.target as HTMLInputElement).checked)} />
                Enable Keep-Alive on alloc
              </label>
              <Button variant="primary" size="sm" onClick={() => void saveCurrentProfile()}>Save Profile</Button>
            </div>
          </div>
        )}
        {profiles.length > 0 ? (
          <div class="profile-list">
            {profiles.map((p) => (
              <div key={p.id} class="profile-row">
                <button class="profile-main" onClick={() => applyProfileToBuilder(p)} title={p.description || "Load into CLI queue"}>
                  <span class="p-name">{p.name}</span>
                  <span class="p-chain">{p.candidates.map(displayCandidateLabel).join(" → ")} · {p.mode}</span>
                </button>
                <div class="row-gap">
                  <Button variant="primary" size="xs" onClick={() => void launchProfile(p)}>Run</Button>
                  <Button variant="ghost" iconOnly size="xs" tone="danger" class="cell-icon-btn" onClick={() => void deleteProfile(p.id)} title="Delete profile" aria-label={`Delete profile ${p.name}`}>
                    <CloseIcon size={12} />
                  </Button>
                </div>
              </div>
            ))}
          </div>
        ) : !showProfileForm ? (
          <div class="muted-note">No saved profiles yet.</div>
        ) : null}
      </section>

      <section class="card">
        <button class="card-head clickable" onClick={() => setShowCliQueue(!cliOpen)} aria-expanded={cliOpen}>
          <span class="row-gap">
            <span>CLI Queue</span>
            <span class="code-tag tone-muted">low priority</span>
            {activeQueues.length > 0 && <span class="pill-count">{activeQueues.length}</span>}
          </span>
          <span class="cfg-chev" aria-hidden="true">
            <ChevronIcon size={11} dir={cliOpen ? "down" : "right"} />
          </span>
        </button>

        {cliOpen && (
          <div class="cli-queue-body">
            {activeQueues.length > 0 && activeQueues.map(renderActiveStrip)}

            <div class="builder-row">
              <input
                class="input xs grow"
                placeholder="Session name (auto if empty)"
                value={qNameSig.value}
                onInput={(e) => (qNameSig.value = (e.target as HTMLInputElement).value)}
              />
              <SegmentedTabs
                options={MODE_OPTIONS}
                value={qModeSig.value}
                ariaLabel="Allocation mode"
                class="cs-mode-tabs"
                onChange={(m) => (qModeSig.value = m)}
              />
              <Button variant="primary" size="sm" class="cs-alloc-btn" onClick={() => void submitQueue()}>Allocate</Button>
            </div>

            <div class="hw-section-lbl">QUEUE · {cands.length}</div>
            <div class="hw-list">
              {cands.length === 0 && <div class="muted-note">Click any hardware below to add it.</div>}
              {cands.map((c, idx) => {
                const key = candidateKey(c);
                const inelig = isCandidateIneligible(c, ov);
                const canHm = !HIGH_MEM_ONLY.has((c.tpu || c.gpu || "CPU").toUpperCase());
                return (
                  <div key={key} class={`hw-row pinned ${inelig ? "inelig" : ""}`}>
                    <span class={`led ${ledClass(key)}`} />
                    <span class="hw-name">{displayCandidateLabel(c)}</span>
                    {liveCountByKey.has(key) && <span class="code-tag tone-ok">LIVE</span>}
                    {inelig && <span class="code-tag tone-muted">N/A</span>}
                    {!liveCountByKey.has(key) && !tryingKeys.has(key) && lastByKey.has(key) && (
                      <span class={`last-tag tone-${lastByKey.get(key)!.tone}`} title={lastByKey.get(key)!.title}>
                        {lastByKey.get(key)!.label}
                      </span>
                    )}
                    <span class="grow" />
                    <div class="hw-row-acts">
                      {canHm && (
                        <button
                          class={`hm-toggle ${c.highMem ? "active" : ""}`}
                          onClick={() => toggleHm(idx)}
                          aria-pressed={Boolean(c.highMem)}
                          title="Toggle High-RAM shape"
                        >
                          HM
                        </button>
                      )}
                      <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn" disabled={idx === 0} onClick={() => moveCand(idx, -1)} aria-label="Move up">
                        <ArrowUpIcon size={12} />
                      </Button>
                      <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn" disabled={idx === cands.length - 1} onClick={() => moveCand(idx, 1)} aria-label="Move down">
                        <ArrowDownIcon size={12} />
                      </Button>
                      <Button variant="ghost" iconOnly size="xs" tone="danger" class="cell-icon-btn" onClick={() => toggleCand(candidateKind(c), c.tpu || c.gpu || "CPU")} aria-label="Remove candidate">
                        <CloseIcon size={12} />
                      </Button>
                    </div>
                  </div>
                );
              })}
            </div>

            <div class="row-between hw-avail-head">
              <span class="hw-section-lbl">AVAILABLE</span>
              <div class="filter-tabs">
                {(["all", "gpu", "tpu", "cpu"] as const).map((f) => (
                  <button key={f} class={`chip-tab ${hwFilter === f ? "active" : ""}`} onClick={() => setHwFilter(f)}>
                    {f.toUpperCase()}
                  </button>
                ))}
              </div>
            </div>
            <div class="hw-list">
              {availEligible.map(renderAvailRow)}
              {availEligible.length === 0 && availIneligible.length === 0 && (
                <div class="muted-note">All matching hardware is already queued.</div>
              )}
              {availIneligible.length > 0 && (
                <>
                  <button class="inelig-disclosure" onClick={() => setShowIneligible(!showIneligible)} aria-expanded={showIneligible}>
                    <span>Ineligible ({availIneligible.length})</span>
                    <span class="cfg-chev" aria-hidden="true">
                      <ChevronIcon size={11} dir={showIneligible ? "down" : "right"} />
                    </span>
                  </button>
                  {showIneligible && availIneligible.map(renderAvailRow)}
                </>
              )}
            </div>

            {finishedQueues.length > 0 && (
              <div class="hist-section">
                <button class="inelig-disclosure" onClick={() => setShowHistory(!showHistory)} aria-expanded={showHistory}>
                  <span>Recent CLI History ({finishedQueues.length})</span>
                  <span class="cfg-chev" aria-hidden="true">
                    <ChevronIcon size={11} dir={showHistory ? "down" : "right"} />
                  </span>
                </button>
                {showHistory && finishedQueues.map((q) => (
                  <div key={q.queueId} class="hist-row">
                    <div class="hist-top">
                      <span class="hist-title">
                        <b>{q.name}</b>{" "}
                        <span class={`code-tag tone-${q.status === "succeeded" ? "ok" : q.status === "cancelled" ? "muted" : "err"}`}>{q.status}</span>
                      </span>
                      {q.allocatedSession && (ov?.sessions || []).some((s) => s.name === q.allocatedSession?.name) && (
                        <Button variant="ghost" size="xs" onClick={() => selectSession(q.allocatedSession!.name)}>Open →</Button>
                      )}
                    </div>
                    {q.candidates.some((c) => c.attempts > 0 || c.status !== "pending") && (
                      <div class="hist-cands">
                        {q.candidates.filter((c) => c.attempts > 0 || c.status !== "pending").map((c) => {
                          const short = fmtAttemptShort(c.status, c.httpStatus, c.durationMs);
                          return (
                            <span key={c.label} class={`last-tag tone-${short.tone}`} title={c.lastError || short.label}>
                              {c.label} {short.label}
                            </span>
                          );
                        })}
                      </div>
                    )}
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </section>
    </div>
  );
}
