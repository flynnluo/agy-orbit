import { useState } from "preact/hooks";
import { Popover } from "./Popover";

export interface SelectOption<T extends string = string> {
  value: T;
  label: string;
}

export interface CustomSelectProps<T extends string = string> {
  options: ReadonlyArray<SelectOption<T>>;
  value: T;
  onChange: (value: T) => void;
  ariaLabel?: string;
  align?: "start" | "end";
}

export function CustomSelect<T extends string = string>({
  options,
  value,
  onChange,
  ariaLabel = "Select option",
  align = "start",
}: CustomSelectProps<T>) {
  const [open, setOpen] = useState(false);
  const current = options.find((o) => o.value === value);

  return (
    <Popover
      open={open}
      onOpenChange={setOpen}
      align={align}
      class="orbit-select-menu"
      trigger={
        <button
          type="button"
          class="orbit-select-trigger"
          aria-label={ariaLabel}
          aria-haspopup="listbox"
          aria-expanded={open}
          onClick={() => setOpen((v) => !v)}
        >
          <span>{current?.label ?? value}</span>
          <svg
            width="12"
            height="12"
            viewBox="0 0 12 12"
            fill="none"
            style={{
              opacity: 0.65,
              transform: open ? "rotate(180deg)" : "rotate(0deg)",
              transition: "transform var(--orbit-dur-fast) var(--orbit-ease-standard)",
            }}
            aria-hidden="true"
          >
            <path
              d="M3 4.5L6 7.5L9 4.5"
              stroke="currentColor"
              stroke-width="1.5"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
        </button>
      }
    >
      <div role="listbox" aria-label={ariaLabel} style={{ display: "flex", flexDirection: "column", gap: "2px" }}>
        {options.map((opt) => {
          const selected = opt.value === value;
          return (
            <button
              key={opt.value}
              type="button"
              role="option"
              aria-selected={selected}
              class="orbit-select-option"
              onClick={() => {
                onChange(opt.value);
                setOpen(false);
              }}
            >
              <span>{opt.label}</span>
              {selected && (
                <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
                  <path
                    d="M2.5 6.2L5 8.7L9.5 3.8"
                    stroke="currentColor"
                    stroke-width="1.6"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                </svg>
              )}
            </button>
          );
        })}
      </div>
    </Popover>
  );
}
