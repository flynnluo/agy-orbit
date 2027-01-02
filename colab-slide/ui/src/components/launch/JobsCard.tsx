import { Button, Collapse } from "../../kit";
import { useState } from "preact/hooks";
import { ChevronIcon, PlusIcon } from "../../icons";
import { ToggleSwitch } from "../Controls";
import {
  callUiAction,
  qCandidatesSig,
  qMaxWaitMinSig,
  qModeSig,
  qPollSecSig,
  showToast,
} from "../../state";
import type { HeadlessJob } from "../../types";

const JOB_STAGES = [
  { id: "queued", label: "queue" },
  { id: "provisioning", label: "alloc" },
  { id: "uploading", label: "up" },
  { id: "executing", label: "exec" },
  { id: "downloading", label: "dl" },
  { id: "stopping", label: "stop" },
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

export function JobsCard({
  activeJobs,
  finishedJobs,
}: {
  activeJobs: HeadlessJob[];
  finishedJobs: HeadlessJob[];
}) {
  const [showJobForm, setShowJobForm] = useState(false);
  const [showJobHistory, setShowJobHistory] = useState(false);
  const [jobScript, setJobScript] = useState("");
  const [jobArgs, setJobArgs] = useState("");
  const [jobKeep, setJobKeep] = useState(false);

  const submitJob = async () => {
    if (!jobScript.trim()) {
      showToast("Enter local script (.py/.ipynb) path.");
      return;
    }
    try {
      await callUiAction("job_create", {
        scriptPath: jobScript.trim(),
        args: jobArgs.trim() ? jobArgs.trim().split(/\s+/) : [],
        candidates: qCandidatesSig.value,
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

  const isEmpty = activeJobs.length === 0 && finishedJobs.length === 0 && !showJobForm;

  return (
    <section class={`card${isEmpty ? " is-compact" : ""}`}>
      <div class="card-head">
        <span class="row-gap">
          <span>Batch Jobs</span>
          {activeJobs.length > 0 ? (
            <span class="pill-count">{activeJobs.length}</span>
          ) : (
            <span class="card-head-meta">{finishedJobs.length > 0 ? `${finishedJobs.length} recent` : "Idle"}</span>
          )}
        </span>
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
          <input
            class="input xs"
            placeholder="Local .py or .ipynb path"
            value={jobScript}
            onInput={(e) => setJobScript((e.target as HTMLInputElement).value)}
          />
          <input
            class="input xs"
            placeholder="Script args (optional)"
            value={jobArgs}
            onInput={(e) => setJobArgs((e.target as HTMLInputElement).value)}
          />
          <div class="row-between">
            <label class="inline-switch-lbl">
              <span>Keep VM after finish</span>
              <ToggleSwitch checked={jobKeep} ariaLabel="Keep VM after finish" onChange={setJobKeep} />
            </label>
            <Button variant="primary" size="sm" class="cfg-btn" onClick={() => void submitJob()}>
              Run Headless
            </Button>
          </div>
        </div>
      )}

      {activeJobs.map((j) => (
        <div key={j.jobId} class="job-card">
          <div class="row-between">
            <span>
              <b>{j.jobId}</b> <span class="muted">{j.scriptPath.split("/").pop()}</span>
            </span>
            <Button variant="ghost" size="xs" tone="danger" onClick={() => void callUiAction("job_cancel", { jobId: j.jobId })}>
              Cancel
            </Button>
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
          <Collapse open={showJobHistory} unmountOnClose>
            {finishedJobs.map((j) => (
              <div key={j.jobId} class="hist-row">
                <div class="hist-top">
                  <span class="hist-title">
                    <b>{j.scriptPath.split("/").pop() || j.jobId}</b>
                    <span class={`ui-badge tone-${j.status === "completed" ? "ok" : j.status === "cancelled" ? "muted" : "err"}`}>
                      {j.status}
                      {typeof j.exitCode === "number" ? ` · ${j.exitCode}` : ""}
                    </span>
                  </span>
                  {j.downloadedFiles?.length > 0 && (
                    <span class="ui-badge tone-info">{j.downloadedFiles.length} file(s)</span>
                  )}
                </div>
                {j.error && <div class="muted-note err-text">{j.error}</div>}
              </div>
            ))}
          </Collapse>
        </div>
      )}
    </section>
  );
}
