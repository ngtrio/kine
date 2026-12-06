import type { ReactNode } from "react";

interface BadgeProps {
  children: ReactNode;
  className?: string;
  title?: string;
}

export function Badge({
  children,
  className = "bg-kine-surface-2 text-kine-secondary ring-kine-line/14",
  title,
}: BadgeProps) {
  return (
    <span
      title={title}
      className={`inline-flex items-center gap-1 rounded-[2px] px-1.5 py-0.5 text-[10px] font-medium tracking-wide ring-1 ${className}`}
    >
      {children}
    </span>
  );
}
