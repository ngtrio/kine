import type { ReactNode } from "react";

interface BadgeProps {
  children: ReactNode;
  className?: string;
  title?: string;
}

export function Badge({
  children,
  className = "bg-slate-800 text-slate-300 ring-slate-700",
  title,
}: BadgeProps) {
  return (
    <span
      title={title}
      className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 text-[11px] font-medium ring-1 ${className}`}
    >
      {children}
    </span>
  );
}
