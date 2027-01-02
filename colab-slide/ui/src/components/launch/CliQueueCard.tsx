import { Button, Collapse, SegmentedTabs, StatusLed, type LedTone } from "../../kit";
import { useRef, useState } from "preact/hooks";
import {
  buildCatalogEntries,
  candidateKey,
  candidateKind,
  displayCandidateLabel,
  fmtAttemptShort,
  fmtCountdown,
  isCandidateIneligible,
  isWarnCandidate,
  queueCandStatusMeta,
  sessionCatalogKey,
  type HwFilter,
} from "../../format";
import { ChevronIcon, CloseIcon, GripIcon, PlusIcon } from "../../icons";
import { UnitNumberInput } from "../Controls";
import {
  callUiAction,
  nowTickSig,
  overviewSig,
  qCandidatesSig,
  qMaxWaitMinSig,
  qModeSig,
  qNameSig,
  qPollSecSig,
  selectSession,
  showToast,
} from "../../state";
import { HIGH_MEM_ONLY, type QueueMode, type QueueTask } from "../../types";

const MODE_OPTIONS = [
  { value: "fallback" as QueueMode, label: "Fallback" },
  { value: "queue" as QueueMode, label: "Queue" },
] as const;

function QueueCountdown({ nextAttemptAt }: { nextAttemptAt: number }) {
  return <> · next {fmtCountdown(nextAttemptAt, nowTickSig.value)}</>;
}

export function CliQueueCard({
  open,
  onToggle,
  activeQueues,
  finishedQueues,
}: {
  open: boolean;
  onToggle: () => void;
  activeQueues: QueueTask[];
  finishedQueues: QueueTask[];
}) {
  const ov = overviewSig.value;
  const [hwFilter, setHwFilter] = useState<HwFilter>("all");
  const [showIneligible, setShowIneligible] = useState(false);
  const [showHistory, setShowHistory] = useState(false);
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
      if (!open) onToggle();
      showToast(`Started ${qModeSig.value} queue.`);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const available = catalog.filter(
    (e) => !queuedKeys.has(`${e.kind}:${e.value}`) && (hwFilter === "all" || e.kind === hwFilter),
  );
  const availEligible = available.filter((e) => e.eligible);
  const availIneligible = available.filter((e) => !e.eligible);
  const ledTone = (key: string): LedTone =>
    liveCountByKey.has(key) ? "idle" : tryingKeys.has(key) ? "streaming" : warnKeys.has(key) ? "aborted" : "hibernated";

  const renderActiveStrip = (q: QueueTask) => {
    const unwinding = q.cancellingInFlight;
    return (
      <div key={q.queueId} class="active-q-strip">
        <div class="row-between">
          <span class="q-meta">
            <b style={{ color: "var(--text-primary)" }}>{q.name}</b> · {q.mode} · r{q.round}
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
        <StatusLed tone={ledTone(key)} size="sm" />
        <span class="hw-name">{e.label}</span>
        <span class="hw-detail" title={e.detail}>{e.detail}</span>
        <span class="hw-add" aria-hidden="true">
          <PlusIcon size={12} />
        </span>
      </button>
    );
  };

  return (
    <section class={`card${!open ? " is-compact" : ""}`}>
      <button class="card-head clickable" onClick={onToggle} aria-expanded={open}>
        <span class="row-gap">
          <span>CLI Queue</span>
          <span class="ui-badge tone-muted">Low priority</span>
          {activeQueues.length > 0 && <span class="pill-count">{activeQueues.length}</span>}
        </span>
        <span class="cfg-chev" aria-hidden="true">
          <ChevronIcon size={12} dir={open ? "down" : "right"} />
        </span>
      </button>

      <Collapse open={open}>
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
              <Button variant="primary" size="sm" class="cs-alloc-btn" onClick={() => void submitQueue()}>
                Allocate
              </Button>
            </div>
            {qModeSig.value === "queue" && (
              <div class="q-timing-grid">
                <div class="q-timing-cell">
                  <span class="set-field-lbl">Poll</span>
                  <UnitNumberInput
                    value={qPollSecSig.value}
                    unit="sec"
                    min={10}
                    max={300}
                    integer
                    width={84}
                    ariaLabel="Poll interval in seconds"
                    onCommit={(v) => (qPollSecSig.value = v)}
                  />
                </div>
                <div class="q-timing-cell">
                  <span class="set-field-lbl">Max wait</span>
                  <UnitNumberInput
                    value={qMaxWaitMinSig.value}
                    unit="min"
                    min={1}
                    max={360}
                    integer
                    width={84}
                    ariaLabel="Max wait in minutes"
                    onCommit={(v) => (qMaxWaitMinSig.value = v)}
                  />
                </div>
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
                  <StatusLed tone={ledTone(key)} size="sm" />
                  <span class="hw-name">{displayCandidateLabel(c)}</span>
                  {liveCountByKey.has(key) && <span class="ui-badge tone-ok">Live</span>}
                  {inelig && <span class="ui-badge tone-muted">N/A</span>}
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
                <Collapse open={showIneligible}>{availIneligible.map(renderAvailRow)}</Collapse>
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
              <Collapse open={showHistory} unmountOnClose>
                {finishedQueues.map((q) => (
                  <div key={q.queueId} class="hist-row">
                    <div class="hist-top">
                      <span class="hist-title">
                        <b>{q.name}</b>{" "}
                        <span class={`ui-badge tone-${q.status === "succeeded" ? "ok" : q.status === "cancelled" ? "muted" : "err"}`}>
                          {q.status}
                        </span>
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
                        {q.candidates
                          .filter((c) => c.attempts > 0 || c.status !== "pending")
                          .map((c) => {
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
              </Collapse>
            </div>
          )}
        </div>
      </Collapse>
    </section>
  );
}
