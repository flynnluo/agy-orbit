import { Button } from "../../kit";
import { useState } from "preact/hooks";
import { displayCandidateLabel } from "../../format";
import { CloseIcon, EditIcon, PlusIcon } from "../../icons";
import { ToggleSwitch } from "../Controls";
import {
  deleteProfile,
  launchProfile,
  overviewSig,
  qCandidatesSig,
  qMaxWaitMinSig,
  qModeSig,
  qPollSecSig,
  showToast,
  upsertProfile,
} from "../../state";
import type { SlideProfile } from "../../types";

export function ProfilesCard({
  profiles,
  webName,
  onApplyProfile,
  onOpenWebAndWatch,
}: {
  profiles: SlideProfile[];
  webName: string;
  onApplyProfile: (p: SlideProfile) => void;
  onOpenWebAndWatch: (url: string, opts?: { name?: string; profile?: string }) => Promise<void>;
}) {
  const ov = overviewSig.value;
  const [showProfileForm, setShowProfileForm] = useState(false);
  const [editingProfId, setEditingProfId] = useState<string | null>(null);
  const [profName, setProfName] = useState("");
  const [profDesc, setProfDesc] = useState("");
  const [profScript, setProfScript] = useState("");
  const [profWebUrl, setProfWebUrl] = useState("");
  const [profKa, setProfKa] = useState(false);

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
        candidates: qCandidatesSig.value,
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

  const isEmpty = profiles.length === 0 && !showProfileForm;

  return (
    <section class={`card${isEmpty ? " is-compact" : ""}`}>
      <div class="card-head">
        <span class="row-gap">
          <span>Profiles</span>
          <span class="card-head-meta">{profiles.length > 0 ? profiles.length : "None"}</span>
        </span>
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
          <input
            class="input xs"
            placeholder="Profile name (e.g. train-a100)"
            value={profName}
            onInput={(e) => setProfName((e.target as HTMLInputElement).value)}
          />
          <input
            class="input xs"
            placeholder="Description (optional)"
            value={profDesc}
            onInput={(e) => setProfDesc((e.target as HTMLInputElement).value)}
          />
          <input
            class="input xs"
            placeholder="Startup .py/.ipynb path (optional)"
            value={profScript}
            onInput={(e) => setProfScript((e.target as HTMLInputElement).value)}
          />
          <input
            class="input xs"
            placeholder="Colab Web template URL (optional)"
            value={profWebUrl}
            onInput={(e) => setProfWebUrl((e.target as HTMLInputElement).value)}
          />
          <div class="row-between">
            <label class="inline-switch-lbl">
              <span>Awake ON on alloc</span>
              <ToggleSwitch checked={profKa} ariaLabel="Awake ON on alloc" onChange={setProfKa} />
            </label>
            <Button variant="primary" size="sm" class="cfg-btn" onClick={() => void saveCurrentProfile()}>
              {editingProfId ? "Update" : "Save Profile"}
            </Button>
          </div>
        </div>
      )}

      {profiles.length > 0 && (
        <div class="profile-list">
          {profiles.map((p) => (
            <div key={p.id} class="profile-row">
              <button class="profile-main" onClick={() => onApplyProfile(p)} title={p.description || "Load into CLI queue"}>
                <span class="p-name">{p.name}</span>
                <span class="p-chain">
                  {p.candidates.map(displayCandidateLabel).join(" → ")} · {p.mode}
                </span>
              </button>
              <div class="row-gap">
                {p.webUrl && (
                  <Button
                    variant="subtle"
                    size="xs"
                    class="nb-save-btn"
                    title="Open profile template URL and auto-watch"
                    onClick={() => void onOpenWebAndWatch(p.webUrl!, { name: webName, profile: p.id })}
                  >
                    Web
                  </Button>
                )}
                <Button variant="primary" size="xs" class="nb-save-btn" onClick={() => void launchProfile(p)}>
                  Run
                </Button>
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
      )}
    </section>
  );
}
