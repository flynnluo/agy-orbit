import { Button, SegmentedTabs } from "../kit";
import { useRef, useState } from "preact/hooks";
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
  ChevronIcon,
  CloseIcon,
  EditIcon,
  ExternalIcon,
  FlatCheckbox,
  GripIcon,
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
  const allJobs = ov?.jobs || [];
  const activeJobs = allJobs.filter((j) => !["completed", "failed", "cancelled"].includes(j.status));
  const finishedJobs = allJobs.filter((j) => ["completed", "failed", "cancelled"].includes(j.status)).slice(0, 8);
  const orphans = ov?.orphans || [];
  const watch = ov?.webWatch;
  const defaultWebUrl = ov?.settings.defaultWebUrl?.trim() || "https://colab.research.google.com/";

  const [hwFilter, setHwFilter] = useState<HwFilter>("all");
  const [showIneligible, setShowIneligible] = useState(false);
  const [showJobForm, setShowJobForm] = useState(false);
  const [showJobHistory, setShowJobHistory] = useState(false);
  const [showProfileForm, setShowProfileForm] = useState(false);
  const [showHistory, setShowHistory] = useState(false);
  const [showCliQueue, setShowCliQueue] = useState(activeQueues.length > 0);
  const [webName, setWebName] = useState("");

  const [editingProfId, setEditingProfId] = useState<string | null>(null);
  const [profName, setProfName] = useState("");
  const [profDesc, setProfDesc] = useState("");
  const [profScript, setProfScript] = useState("");
  const [profWebUrl, setProfWebUrl] = useState("");
  const [profKa, setProfKa] = useState(false);

  const [jobScript, setJobScript] = useState("");
  const [jobArgs, setJobArgs] = useState("");
  const [jobKeep, setJobKeep] = useState(false);

  const [dragIdx, setDragIdx] = useState<number | null>(null);
  const dragIdxRef = useRef<number | null>(null);
  const queueListRef = useRef<HTMLDivElement>(null);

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

  const toggleHm = (idx: number) => {
    qCandidatesSig.value = cands.map((c, i) => (i === idx ? { ...c, highMem: !c.highMem } : c));
  };

  const onCandPointerDown = (idx: number, e: PointerEvent) => {
    if (e.button !== 0 || cands.length < 2) return;
    e.preventDefault();
    const target = e.currentTarget as HTMLElement;
    target.setPointerCapture?.(e.pointerId);
    dragIdxRef.current = idx;
    setDragIdx(idx);

    const onMove = (mv: PointerEvent) => {
      const from = dragIdxRef.current;
      const container = queueListRef.current;
      if (from === null || !container) return;
      const rows = Array.from(container.querySelectorAll<HTMLElement>(".hw-row.pinned"));
      let over = from;
      for (let i = 0; i < rows.length; i++) {
        const r = rows[i].getBoundingClientRect();
        if (mv.clientY >= r.top && mv.clientY <= r.bottom) {
          over = i;
          break;
        }
      }
      if (over !== from) {
        const next = [...qCandidatesSig.value];
        const [item] = next.splice(from, 1);
        next.splice(over, 0, item);
        qCandidatesSig.value = next;
        dragIdxRef.current = over;
        setDragIdx(over);
      }
    };
    const cleanup = () => {
      dragIdxRef.current = null;
      setDragIdx(null);
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", cleanup);
      window.removeEventListener("pointercancel", cleanup);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", cleanup);
    window.addEventListener("pointercancel", cleanup);
  };

  const openWebAndWatch = async (url: string, opts?: { name?: string; profile?: string }) => {
    await openLink(url);
    try {
      await callUiAction("web_watch_start", {
        ...(opts?.name?.trim() ? { name: opts.name.trim() } : {}),
        ...(opts?.profile ? { profile: opts.profile } : {}),
        timeoutSec: 180,
      });
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const adoptOrphan = async (endpoint: string) => {
    try {
      await callUiAction("adopt_orphan", {
        endpoint,
        ...(webName.trim() ? { name: webName.trim() } : {}),
      });
      setWebName("");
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

  const resetProfileForm = () => {
    setEditingProfId(null);
    setProfName("");
    setProfDesc("");
    setProfScript("");
    setProfWebUrl("");
    setProfKa(false);
    setShowProfileForm(false);
  };

  const editProfile = (p: SlideProfile) => {
    setEditingProfId(p.id);
    setProfName(p.name);
    setProfDesc(p.description || "");
    setProfScript(p.startupScript || "");
    setProfWebUrl(p.webUrl || "");
    setProfKa(Boolean(p.keepAlive?.enabled));
    qCandidatesSig.value = p.candidates;
    qModeSig.value = p.mode;
    qPollSecSig.value = p.pollIntervalSec;
    qMaxWaitMinSig.value = p.maxWaitMin;
    setShowProfileForm(true);
  };

  const saveCurrentProfile = async () => {
    if (!profName.trim()) {
      showToast("Profile name is required.");
      return;
    }
    try {
      await upsertProfile({
        ...(editingProfId ? { id: editingProfId } : {}),
        name: profName.trim(),
        description: profDesc.trim(),
        candidates: cands,
        mode: qModeSig.value,
        pollIntervalSec: qPollSecSig.value,
        maxWaitMin: qMaxWaitMinSig.value,
        startupScript: profScript.trim() || null,
        webUrl: profWebUrl.trim() || null,
        keepAlive: {
          enabled: profKa,
          mode: ov?.settings.defaultKeepAliveMode || "kernel",
          intervalMin: ov?.settings.defaultKeepAliveIntervalMin || 10,
          maxHours: ov?.settings.defaultKeepAliveMaxHours || 4,
          stopOnExpire: false,
        },
      });
      resetProfileForm();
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

  const profiles = ov?.profiles || [];
  const cliOpen = showCliQueue;

  return (
    <div class="panel-body">
      <section class="card">
        <div class="card-head">
          <span>Web Launch &amp; Watch</span>
          <span class="code-tag tone-ok">Priority</span>
        </div>
        <div class="muted-note">
          Opens Colab Web and watches for 3 min to auto-adopt the new runtime with zero CLI 429 risk.
        </div>
        <div class="builder-row">
          <input
            class="input xs grow"
            placeholder="Session name (auto: web-<hw>-1)"
            value={webName}
            onInput={(e) => setWebName((e.target as HTMLInputElement).value)}
          />
        </div>
        <div class="launch-actions">
          <Button
            variant="primary"
            size="sm"
            class="launch-web-btn"
            onClick={() => void openWebAndWatch(defaultWebUrl, { name: webName })}
          >
            <span>Open Colab Web</span>
            <ExternalIcon size={12} />
          </Button>
          <Button variant="subtle" size="sm" class="launch-sync-btn" aria-busy={refreshingSig.value} onClick={() => void loadOverview(true, true)}>
            <RefreshIcon size={14} class={refreshingSig.value ? "orbit-spin-smooth" : undefined} />
            <span>Sync</span>
          </Button>
        </div>

        {watch?.active && (
          <div class="watch-banner">
            <span class="row-gap" style={{ minWidth: 0 }}>
              <span class="led busy" />
              <span class="watch-txt">
                Watching{watch.preferredName ? ` '${watch.preferredName}'` : ""}{watch.expiresAt ? ` · ${fmtCountdown(watch.expiresAt, nowTickSig.value)}` : ""}
              </span>
            </span>
            <Button variant="ghost" size="xs" tone="danger" onClick={() => void callUiAction("web_watch_stop")}>
              Stop
            </Button>
          </div>
        )}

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
        ) : !watch?.active ? (
          <div class="muted-note">No unassigned browser runtimes detected yet.</div>
        ) : null}
      </section>

      <section class="card">
        <div class="card-head">
          <span>Headless Batch Jobs · <span class="tabular">{activeJobs.length}</span></span>
          <Button variant="subtle" size="xs" class="card-head-btn" onClick={() => setShowJobForm(!showJobForm)}>
            {showJobForm ? (
              <span>Close</span>
            ) : (
              <>
                <PlusIcon size={12} />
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
              <FlatCheckbox checked={jobKeep} onChange={setJobKeep}>
                Keep VM after finish
              </FlatCheckbox>
              <Button variant="primary" size="sm" class="cfg-btn" onClick={() => void submitJob()}>Run Headless</Button>
            </div>
          </div>
        )}
        {activeJobs.length === 0 && !showJobForm && (
          <div class="muted-note compact-empty">No running batch jobs.</div>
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
        {finishedJobs.length > 0 && (
          <div class="hist-section">
            <button class="inelig-disclosure" onClick={() => setShowJobHistory(!showJobHistory)} aria-expanded={showJobHistory}>
              <span>Recent Jobs ({finishedJobs.length})</span>
              <span class="cfg-chev" aria-hidden="true">
                <ChevronIcon size={12} dir={showJobHistory ? "down" : "right"} />
              </span>
            </button>
            {showJobHistory && finishedJobs.map((j) => (
              <div key={j.jobId} class="hist-row">
                <div class="hist-top">
                  <span class="hist-title">
                    <b>{j.scriptPath.split("/").pop() || j.jobId}</b>
                    <span class={`code-tag tone-${j.status === "completed" ? "ok" : j.status === "cancelled" ? "muted" : "err"}`}>
                      {j.status}{typeof j.exitCode === "number" ? ` · ${j.exitCode}` : ""}
                    </span>
                  </span>
                  {j.downloadedFiles?.length > 0 && (
                    <span class="code-tag tone-info">{j.downloadedFiles.length} file(s)</span>
                  )}
                </div>
                {j.error && <div class="muted-note err-text">{j.error}</div>}
              </div>
            ))}
          </div>
        )}
      </section>

      <section class="card">
        <div class="card-head">
          <span>Profiles · <span class="tabular">{profiles.length}</span></span>
          <Button
            variant="subtle"
            size="xs"
            class="card-head-btn"
            onClick={() => (showProfileForm ? resetProfileForm() : setShowProfileForm(true))}
          >
            {showProfileForm ? (
              <span>Close</span>
            ) : (
              <>
                <PlusIcon size={12} />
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
            <input class="input xs" placeholder="Colab Web template URL (optional)" value={profWebUrl} onInput={(e) => setProfWebUrl((e.target as HTMLInputElement).value)} />
            <div class="row-between">
              <FlatCheckbox checked={profKa} onChange={setProfKa}>
                Awake ON on alloc
              </FlatCheckbox>
              <Button variant="primary" size="sm" class="cfg-btn" onClick={() => void saveCurrentProfile()}>
                {editingProfId ? "Update" : "Save Profile"}
              </Button>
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
                  {p.webUrl && (
                    <Button
                      variant="subtle"
                      size="xs"
                      class="nb-save-btn"
                      title="Open profile template URL and auto-watch"
                      onClick={() => void openWebAndWatch(p.webUrl!, { name: webName, profile: p.id })}
                    >
                      Web
                    </Button>
                  )}
                  <Button variant="primary" size="xs" class="nb-save-btn" onClick={() => void launchProfile(p)}>Run</Button>
                  <button
                    type="button"
                    class="icon-act-btn"
                    onClick={() => editProfile(p)}
                    title="Edit profile"
                    aria-label={`Edit profile ${p.name}`}
                  >
                    <EditIcon size={12} />
                  </button>
                  <button
                    type="button"
                    class="icon-act-btn icon-act-del"
                    onClick={() => void deleteProfile(p.id)}
                    title="Delete profile"
                    aria-label={`Delete profile ${p.name}`}
                  >
                    <CloseIcon size={12} />
                  </button>
                </div>
              </div>
            ))}
          </div>
        ) : !showProfileForm ? (
          <div class="muted-note compact-empty">No saved profiles yet.</div>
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
            <ChevronIcon size={12} dir={cliOpen ? "down" : "right"} />
          </span>
        </button>

        {cliOpen && (
          <div class="cli-queue-body">
            {activeQueues.length > 0 && activeQueues.map(renderActiveStrip)}

            <div class="builder-stack">
              <input
                class="input xs"
                placeholder="Session name (auto if empty)"
                value={qNameSig.value}
                onInput={(e) => (qNameSig.value = (e.target as HTMLInputElement).value)}
              />
              <div class="row-between">
                <SegmentedTabs
                  options={MODE_OPTIONS}
                  value={qModeSig.value}
                  ariaLabel="Allocation mode"
                  class="cs-mode-tabs"
                  onChange={(m) => (qModeSig.value = m)}
                />
                <Button variant="primary" size="sm" class="cs-alloc-btn" onClick={() => void submitQueue()}>Allocate</Button>
              </div>
              {qModeSig.value === "queue" && (
                <div class="field-row q-timing-row">
                  <label class="muted xs-txt">Poll</label>
                  <input
                    type="number"
                    class="input xs num"
                    min={10}
                    max={300}
                    value={qPollSecSig.value}
                    onChange={(e) => {
                      const v = Number((e.target as HTMLInputElement).value);
                      if (Number.isFinite(v)) qPollSecSig.value = Math.min(300, Math.max(10, Math.round(v)));
                    }}
                  />
                  <span class="muted xs-txt">s</span>
                  <label class="muted xs-txt" style={{ marginLeft: "6px" }}>Max wait</label>
                  <input
                    type="number"
                    class="input xs num"
                    min={1}
                    max={360}
                    value={qMaxWaitMinSig.value}
                    onChange={(e) => {
                      const v = Number((e.target as HTMLInputElement).value);
                      if (Number.isFinite(v)) qMaxWaitMinSig.value = Math.min(360, Math.max(1, Math.round(v)));
                    }}
                  />
                  <span class="muted xs-txt">m</span>
                </div>
              )}
            </div>

            <div class="hw-section-lbl">QUEUE · {cands.length}</div>
            <div ref={queueListRef} class="hw-list">
              {cands.length === 0 && <div class="muted-note hw-empty">Click any hardware below to add it.</div>}
              {cands.map((c, idx) => {
                const key = candidateKey(c);
                const inelig = isCandidateIneligible(c, ov);
                const canHm = !HIGH_MEM_ONLY.has((c.tpu || c.gpu || "CPU").toUpperCase());
                return (
                  <div key={key} class={`hw-row pinned ${inelig ? "inelig" : ""} ${dragIdx === idx ? "is-dragging" : ""}`}>
                    <span
                      class="drag-handle"
                      onPointerDown={(e) => onCandPointerDown(idx, e as unknown as PointerEvent)}
                      title="Drag to reorder"
                      aria-label="Drag to reorder"
                    >
                      <GripIcon size={12} />
                    </span>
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
                      <button
                        type="button"
                        class="icon-act-btn icon-act-del"
                        onClick={() => toggleCand(candidateKind(c), c.tpu || c.gpu || "CPU")}
                        title="Remove candidate"
                        aria-label="Remove candidate"
                      >
                        <CloseIcon size={12} />
                      </button>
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
                      <ChevronIcon size={12} dir={showIneligible ? "down" : "right"} />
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
                    <ChevronIcon size={12} dir={showHistory ? "down" : "right"} />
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
                        <Button variant="ghost" size="xs" class="nb-save-btn" onClick={() => selectSession(q.allocatedSession!.name)}>
                          <span>Open</span>
                          <ChevronIcon size={12} dir="right" />
                        </Button>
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
