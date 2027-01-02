import { useEffect, useState } from "preact/hooks";

export function ToggleSwitch({
  checked,
  onChange,
  disabled,
  ariaLabel,
  title,
  tone = "accent",
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  ariaLabel: string;
  title?: string;
  tone?: "accent" | "ok";
}) {
  return (
    <label
      class={`cs-switch${checked ? " is-on" : ""}${tone === "ok" ? " tone-ok" : ""}${disabled ? " is-disabled" : ""}`}
      title={title}
    >
      <input
        type="checkbox"
        role="switch"
        class="cs-switch-in"
        aria-label={ariaLabel}
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange((e.target as HTMLInputElement).checked)}
      />
      <span class="cs-switch-track" aria-hidden="true">
        <span class="cs-switch-thumb" />
      </span>
    </label>
  );
}

export function UnitNumberInput({
  value,
  unit,
  min,
  max,
  step = 1,
  integer = false,
  disabled,
  dim,
  ariaLabel,
  width,
  onCommit,
}: {
  value: number;
  unit: string;
  min?: number;
  max?: number;
  step?: number;
  integer?: boolean;
  disabled?: boolean;
  dim?: boolean;
  ariaLabel: string;
  width?: number;
  onCommit: (val: number) => void;
}) {
  const [draft, setDraft] = useState(String(value));

  useEffect(() => {
    setDraft(String(value));
  }, [value]);

  const commit = (rawStr: string) => {
    const trimmed = rawStr.trim();
    if (!trimmed) {
      setDraft(String(value));
      return;
    }
    let parsed = Number(trimmed);
    if (!Number.isFinite(parsed)) {
      setDraft(String(value));
      return;
    }
    if (integer) parsed = Math.round(parsed);
    if (typeof min === "number") parsed = Math.max(min, parsed);
    if (typeof max === "number") parsed = Math.min(max, parsed);
    setDraft(String(parsed));
    if (parsed !== value) onCommit(parsed);
  };

  return (
    <span
      class={`cs-unit-field${dim ? " is-dim" : ""}${disabled ? " is-disabled" : ""}`}
      style={width ? { width: `${width}px` } : undefined}
    >
      <input
        type="number"
        class="cs-unit-in"
        aria-label={ariaLabel}
        min={min}
        max={max}
        step={step}
        disabled={disabled}
        value={draft}
        onInput={(e) => setDraft((e.target as HTMLInputElement).value)}
        onBlur={(e) => commit((e.target as HTMLInputElement).value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            commit((e.target as HTMLInputElement).value);
            (e.target as HTMLInputElement).blur();
          } else if (e.key === "Escape") {
            setDraft(String(value));
            (e.target as HTMLInputElement).blur();
          }
        }}
      />
      <span class="cs-unit-suffix" aria-hidden="true">{unit}</span>
    </span>
  );
}
