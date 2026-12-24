import type { ComponentChildren, JSX } from "preact";

export type ButtonVariant = "ghost" | "subtle" | "primary" | "danger";
export type ButtonSize = "xs" | "sm" | "md";
export type ButtonTone = "danger" | "warn";

export interface ButtonProps extends Omit<JSX.HTMLAttributes<HTMLButtonElement>, "size"> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  tone?: ButtonTone;
  active?: boolean;
  iconOnly?: boolean;
  disabled?: boolean;
  type?: "button" | "submit" | "reset";
  children?: ComponentChildren;
}

export function Button({
  variant = "subtle",
  size = "md",
  tone,
  active = false,
  iconOnly = false,
  class: className,
  type = "button",
  children,
  ...rest
}: ButtonProps) {
  const classes = [
    "orbit-btn",
    `orbit-btn--${variant}`,
    size === "sm" ? "orbit-btn--sm" : size === "xs" ? "orbit-btn--xs" : "",
    tone ? `is-${tone}` : "",
    active ? "is-active" : "",
    iconOnly ? "orbit-btn--icon" : "",
    className ?? "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <button type={type} class={classes} {...rest}>
      {children}
    </button>
  );
}
