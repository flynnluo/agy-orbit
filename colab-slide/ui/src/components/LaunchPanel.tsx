import { useState } from "preact/hooks";
import { openLink } from "../bridge";
import { isActiveQueue } from "../format";
import {
  callUiAction,
  overviewSig,
  qCandidatesSig,
  qMaxWaitMinSig,
  qModeSig,
  qPollSecSig,
  showToast,
} from "../state";
import type { SlideProfile } from "../types";
import { CliQueueCard } from "./launch/CliQueueCard";
import { JobsCard } from "./launch/JobsCard";
import { ProfilesCard } from "./launch/ProfilesCard";
import { WebLaunchCard } from "./launch/WebLaunchCard";

export function LaunchPanel() {
  const ov = overviewSig.value;
  const activeQueues = (ov?.queues || []).filter(isActiveQueue);
  const finishedQueues = (ov?.queues || []).filter((q) => !isActiveQueue(q)).slice(0, 6);
  const allJobs = ov?.jobs || [];
  const activeJobs = allJobs.filter((j) => !["completed", "failed", "cancelled"].includes(j.status));
  const finishedJobs = allJobs.filter((j) => ["completed", "failed", "cancelled"].includes(j.status)).slice(0, 8);
  const orphans = ov?.orphans || [];
  const profiles = ov?.profiles || [];
  const watch = ov?.webWatch;
  const defaultWebUrl = ov?.settings.defaultWebUrl?.trim() || "https://colab.research.google.com/";

  const [webName, setWebName] = useState("");
  const [showCliQueue, setShowCliQueue] = useState(activeQueues.length > 0);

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

  const applyProfileToBuilder = (p: SlideProfile) => {
    qCandidatesSig.value = p.candidates;
    qModeSig.value = p.mode;
    qPollSecSig.value = p.pollIntervalSec;
    qMaxWaitMinSig.value = p.maxWaitMin;
    setShowCliQueue(true);
    showToast(`Loaded '${p.name}' into CLI queue.`);
  };

  return (
    <div class="panel-body">
      <WebLaunchCard
        defaultWebUrl={defaultWebUrl}
        watch={watch}
        orphans={orphans}
        webName={webName}
        onWebNameChange={setWebName}
        onOpenWebAndWatch={openWebAndWatch}
      />
      <JobsCard activeJobs={activeJobs} finishedJobs={finishedJobs} />
      <ProfilesCard
        profiles={profiles}
        webName={webName}
        onApplyProfile={applyProfileToBuilder}
        onOpenWebAndWatch={openWebAndWatch}
      />
      <CliQueueCard
        open={showCliQueue}
        onToggle={() => setShowCliQueue((v) => !v)}
        activeQueues={activeQueues}
        finishedQueues={finishedQueues}
      />
    </div>
  );
}
