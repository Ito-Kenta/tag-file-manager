import type { ButtonHTMLAttributes } from "react";

export type ButtonVariant = "primary" | "normal" | "icon";

type Props = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: ButtonVariant;
};

export function Button({
  variant = "normal",
  className,
  type = "button",
  ...props
}: Props) {
  const classes = ["btn", `btn-${variant}`, className].filter(Boolean).join(" ");
  return <button type={type} className={classes} {...props} />;
}
