import { ApiError } from "../api/client";

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB", "PB"];
  const idx = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const val = bytes / 1024 ** idx;
  return `${val >= 100 ? val.toFixed(0) : val >= 10 ? val.toFixed(1) : val.toFixed(2)} ${units[idx]}`;
}

export function formatRatio(ratio: number | null | undefined): string {
  if (ratio == null || !Number.isFinite(ratio)) return "—";
  if (ratio >= 100) return "∞";
  return ratio.toFixed(2);
}

export function formatNumber(val: number | null | undefined): string {
  if (val == null || !Number.isFinite(val)) return "—";
  return new Intl.NumberFormat("zh-CN", { maximumFractionDigits: 1 }).format(val);
}

export function formatDateTime(ts: string | null | undefined): string {
  if (!ts) return "—";
  return ts.replace("T", " ").replace("Z", "").slice(0, 19);
}

export function tmdbPosterUrl(path: string | null | undefined, size: "w185" | "w342" | "w500" = "w342"): string | null {
  if (!path) return null;
  if (path.startsWith("http://") || path.startsWith("https://")) return path;
  const clean = path.startsWith("/") ? path : `/${path}`;
  return `https://image.tmdb.org/t/p/${size}${clean}`;
}

export function extractErrorMessage(err: unknown, fallback = "操作失败，请重试"): string {
  if (err instanceof ApiError) return err.message;
  if (err instanceof Error && err.message) return err.message;
  return fallback;
}

export function formatEpisodeCode(season: number | null | undefined, episode: number | null | undefined): string {
  const s = season != null ? `S${String(season).padStart(2, "0")}` : "";
  const e = episode != null ? `E${String(episode).padStart(2, "0")}` : "";
  return s || e ? `${s}${e}` : "—";
}

export function promoMeta(promo: string | null | undefined): {
  label: string;
  className: string;
} | null {
  switch ((promo ?? "none").toLowerCase()) {
    case "two_x_free":
    case "2xfree":
      return {
        label: "2xFree",
        className: "bg-emerald-500/20 text-emerald-300 ring-emerald-500/40",
      };
    case "free":
      return {
        label: "Free",
        className: "bg-teal-500/15 text-teal-300 ring-teal-500/35",
      };
    case "half":
    case "50%":
      return {
        label: "50%",
        className: "bg-sky-500/15 text-sky-300 ring-sky-500/35",
      };
    case "two_x":
    case "2x":
      return {
        label: "2xUp",
        className: "bg-violet-500/15 text-violet-300 ring-violet-500/35",
      };
    default:
      return null;
  }
}

export function healthMeta(status: string | null | undefined): {
  label: string;
  className: string;
  dotClass: string;
} {
  switch ((status ?? "unknown").toLowerCase()) {
    case "ok":
    case "healthy":
      return {
        label: "正常",
        className: "bg-emerald-500/15 text-emerald-300 ring-emerald-500/30",
        dotClass: "bg-emerald-400",
      };
    case "error":
    case "unhealthy":
    case "failed":
      return {
        label: "异常",
        className: "bg-rose-500/15 text-rose-300 ring-rose-500/30",
        dotClass: "bg-rose-400",
      };
    default:
      return {
        label: "未检测",
        className: "bg-slate-800 text-slate-400 ring-slate-700",
        dotClass: "bg-slate-500",
      };
  }
}

export function downloadStatusMeta(status: string): {
  label: string;
  className: string;
} {
  switch (status) {
    case "queued":
      return { label: "排队中", className: "bg-slate-800 text-slate-300 ring-slate-700" };
    case "downloading":
      return { label: "下载中", className: "bg-sky-500/15 text-sky-300 ring-sky-500/30" };
    case "completed":
      return { label: "已下载", className: "bg-indigo-500/15 text-indigo-300 ring-indigo-500/30" };
    case "organized":
      return { label: "已入库", className: "bg-emerald-500/15 text-emerald-300 ring-emerald-500/30" };
    case "manual_pending":
      return { label: "待人工识别", className: "bg-amber-500/15 text-amber-300 ring-amber-500/30" };
    case "failed":
      return { label: "失败", className: "bg-rose-500/15 text-rose-300 ring-rose-500/30" };
    default:
      return { label: status, className: "bg-slate-800 text-slate-300 ring-slate-700" };
  }
}

export function transferStatusMeta(status: string): {
  label: string;
  className: string;
} {
  switch (status) {
    case "linked":
      return { label: "硬链接成功", className: "bg-emerald-500/15 text-emerald-300 ring-emerald-500/30" };
    case "manual_pending":
      return { label: "待人工识别", className: "bg-amber-500/15 text-amber-300 ring-amber-500/30" };
    case "failed":
      return { label: "整理失败", className: "bg-rose-500/15 text-rose-300 ring-rose-500/30" };
    default:
      return { label: status, className: "bg-slate-800 text-slate-300 ring-slate-700" };
  }
}

export function episodeStatusMeta(status: string): {
  label: string;
  className: string;
} {
  switch (status) {
    case "in_emby":
      return {
        label: "Emby 已有",
        className: "bg-emerald-500/15 text-emerald-300 ring-emerald-500/35",
      };
    case "organized":
      return {
        label: "已硬链入库",
        className: "bg-teal-500/15 text-teal-300 ring-teal-500/35",
      };
    case "downloading":
      return {
        label: "下载中",
        className: "bg-indigo-500/20 text-indigo-300 ring-indigo-500/40",
      };
    case "missing":
    default:
      return {
        label: "缺失",
        className: "bg-slate-800/90 text-slate-400 ring-slate-700",
      };
  }
}

export function subscriptionStatusMeta(status: string): {
  label: string;
  className: string;
} {
  switch (status) {
    case "active":
      return { label: "追更中", className: "bg-emerald-500/15 text-emerald-300 ring-emerald-500/30" };
    case "paused":
      return { label: "已暂停", className: "bg-amber-500/15 text-amber-300 ring-amber-500/30" };
    case "completed":
      return { label: "已完成", className: "bg-indigo-500/15 text-indigo-300 ring-indigo-500/30" };
    default:
      return { label: status, className: "bg-slate-800 text-slate-300 ring-slate-700" };
  }
}
