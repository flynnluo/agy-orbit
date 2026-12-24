import { Button, CustomSelect, SegmentedTabs } from "@agy-orbit/ui";
import { useEffect, useState } from "preact/hooks";
import { formatThinkingLabel, getModelDisplayLabel } from "../render-utils";
import {
  createNewSession,
  defaultCwd,
  getThinkingLevelsForModel,
  modelsCatalog,
  openOverlay,
} from "../state";
import type { SessionMode, ThinkingLevel } from "../types";

const MODE_HINTS: Record<"default" | SessionMode, string> = {
  default: "Default pi tools and MCP config.",
  readonly: "Tools limited to read, grep, find, ls (--no-mcp, !cmd disabled).",
  write: "Workspace-scoped write guard for the selected directory.",
};

export function NewSessionPanel() {
  const isOpen = openOverlay.value === "new";
  const [cwd, setCwd] = useState(defaultCwd.value);
  const [mode, setMode] = useState<"default" | SessionMode>("default");
  const [model, setModel] = useState("");
  const [thinking, setThinking] = useState("");
  const [name, setName] = useState("");
  const [prompt, setPrompt] = useState("");
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    if (isOpen && !cwd && defaultCwd.value) setCwd(defaultCwd.value);
  }, [isOpen, defaultCwd.value]);

  if (!isOpen) return null;

  const catalog = modelsCatalog.value;
  const levels = getThinkingLevelsForModel(model || undefined, catalog);
  const validThinking = thinking && levels.includes(thinking as ThinkingLevel) ? thinking : "";

  const modelOptions = [
    { value: "", label: "Default model" },
    ...catalog.map((m) => ({ value: m.fullId, label: getModelDisplayLabel(m) })),
  ];
  const thinkingOptions = [
    { value: "", label: "Default" },
    ...levels.map((l) => ({ value: l, label: formatThinkingLabel(l) })),
  ];

  const handleCreate = async () => {
    if (submitting) return;
    setSubmitting(true);
    const ok = await createNewSession({
      cwd,
      mode: mode === "default" ? undefined : mode,
      model: model || undefined,
      thinking: validThinking || undefined,
      name,
      prompt,
    });
    setSubmitting(false);
    if (ok) {
      setName("");
      setPrompt("");
    }
  };

  return (
    <section
      class="orbit-glass-popover ps-drawer"
      aria-label="New session"
      onClick={(e) => e.stopPropagation()}
    >
      <div class="ps-drawer-head">
        <strong>New session</strong>
        <button type="button" class="ps-link-btn" onClick={() => (openOverlay.value = null)}>
          Cancel
        </button>
      </div>

      <label class="ps-field">
        <span>Working directory</span>
        <input
          type="text"
          value={cwd}
          placeholder="/path/to/workspace"
          spellcheck={false}
          onInput={(e) => setCwd((e.currentTarget as HTMLInputElement).value)}
        />
      </label>

      <div class="ps-field">
        <span>Mode</span>
        <SegmentedTabs<"default" | SessionMode>
          ariaLabel="Session mode"
          value={mode}
          onChange={setMode}
          options={[
            { value: "default", label: "Default" },
            { value: "readonly", label: "Read-only" },
            { value: "write", label: "Write" },
          ]}
        />
        <div class="ps-field-hint">{MODE_HINTS[mode]}</div>
      </div>

      <div class="ps-field-row">
        <div class="ps-field">
          <span>Model</span>
          <CustomSelect
            ariaLabel="Model"
            options={modelOptions}
            value={model}
            onChange={(val) => {
              setModel(val);
              const nextLevels = getThinkingLevelsForModel(val || undefined, catalog);
              if (thinking && !nextLevels.includes(thinking as ThinkingLevel)) setThinking("");
            }}
          />
        </div>
        <div class="ps-field">
          <span>Thinking</span>
          <CustomSelect
            ariaLabel="Thinking level"
            align="end"
            options={thinkingOptions}
            value={validThinking}
            onChange={setThinking}
          />
        </div>
      </div>

      <label class="ps-field">
        <span>Name (optional)</span>
        <input
          type="text"
          value={name}
          placeholder="e.g. Build script audit"
          onInput={(e) => setName((e.currentTarget as HTMLInputElement).value)}
        />
      </label>

      <label class="ps-field">
        <span>Initial prompt (optional)</span>
        <textarea
          rows={2}
          value={prompt}
          placeholder="Leave blank to start an idle session"
          onInput={(e) => setPrompt((e.currentTarget as HTMLTextAreaElement).value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && !e.isComposing) {
              e.preventDefault();
              void handleCreate();
            }
          }}
        />
      </label>

      <div style={{ display: "flex", justifyContent: "flex-end", paddingTop: "2px" }}>
        <Button variant="primary" size="sm" disabled={submitting} onClick={() => void handleCreate()}>
          Create &amp; open
        </Button>
      </div>
    </section>
  );
}
