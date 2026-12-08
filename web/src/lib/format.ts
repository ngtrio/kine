import { ApiError } from "../api/client";

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB", "PB"];
  const idx = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const val = bytes / 1024 ** idx;
  return `${val >= 100 ? val.toFixed(0) : val >= 10 ? val.toFixed(1) : val.toFixed(2)} ${units[idx]}`;
}

export function formatSpeed(bytesPerSec: number | null | undefined): string {
  if (bytesPerSec == null || !Number.isFinite(bytesPerSec) || bytesPerSec < 0) return "—";
  return `${formatBytes(bytesPerSec)}/s`;
}

export function formatEta(seconds: number | null | undefined): string {
  if (seconds == null || !Number.isFinite(seconds) || seconds < 0) return "—";
  const total = Math.floor(seconds);
  if (total < 60) return `${total}s`;
  const mins = Math.floor(total / 60);
  const secs = total % 60;
  if (mins < 60) return `${mins}m ${String(secs).padStart(2, "0")}s`;
  const hours = Math.floor(mins / 60);
  const remMins = mins % 60;
  if (hours < 24) return `${hours}h ${String(remMins).padStart(2, "0")}m`;
  const days = Math.floor(hours / 24);
  const remHours = hours % 24;
  return `${days}d ${remHours}h`;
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
  const trimmed = ts.trim();
  if (!trimmed) return "—";

  // Normalize SQLite UTC timestamps ("YYYY-MM-DD HH:MM:SS" or ISO without timezone) as UTC
  // so `Date` converts them accurately into the browser's local timezone.
  const hasTz = /(?:[zZ]|[+-]\d{2}:?\d{2})$/.test(trimmed);
  const isoCandidate = /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}/.test(trimmed)
    ? `${trimmed.replace(" ", "T")}${hasTz ? "" : "Z"}`
    : !hasTz && /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}/.test(trimmed)
      ? `${trimmed}Z`
      : trimmed;

  const d = new Date(isoCandidate);
  if (Number.isNaN(d.getTime())) {
    return trimmed.replace("T", " ").replace("Z", "").slice(0, 19);
  }
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

export function tmdbPosterUrl(
  path: string | null | undefined,
  size: "w185" | "w342" | "w500" = "w342",
): string | null {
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

export function formatEpisodeCode(
  season: number | null | undefined,
  episode: number | null | undefined,
): string {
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
        label: "2xFREE",
        className: "bg-kine-sage/16 text-kine-sage-text ring-kine-sage/35 font-tech",
      };
    case "free":
      return {
        label: "FREE",
        className: "bg-kine-sage/12 text-kine-sage-text ring-kine-sage/30 font-tech",
      };
    case "half":
    case "50%":
      return {
        label: "50%",
        className: "bg-kine-accent/14 text-kine-accent-text ring-kine-accent/35 font-tech",
      };
    case "two_x":
    case "2x":
      return {
        label: "2xUP",
        className: "bg-kine-steel/14 text-kine-steel-text ring-kine-steel/35 font-tech",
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
        className: "bg-kine-sage/12 text-kine-sage-text ring-kine-sage/30",
        dotClass: "bg-kine-sage",
      };
    case "error":
    case "unhealthy":
    case "failed":
      return {
        label: "异常",
        className: "bg-kine-crimson/15 text-kine-crimson-text ring-kine-crimson/40",
        dotClass: "bg-kine-crimson",
      };
    default:
      return {
        label: "未检测",
        className: "bg-kine-surface-2 text-kine-muted ring-kine-line/14",
        dotClass: "bg-kine-muted",
      };
  }
}

export function downloadStatusMeta(status: string): {
  label: string;
  className: string;
} {
  switch (status) {
    case "queued":
      return {
        label: "排队中",
        className: "bg-kine-surface-2 text-kine-secondary ring-kine-line/14",
      };
    case "downloading":
      return {
        label: "下载中",
        className: "bg-kine-accent/15 text-kine-accent-text ring-kine-accent/40",
      };
    case "completed":
      return {
        label: "已下载",
        className: "bg-kine-steel/14 text-kine-steel-text ring-kine-steel/35",
      };
    case "organized":
      return {
        label: "已入库",
        className: "bg-kine-sage/14 text-kine-sage-text ring-kine-sage/35",
      };
    case "manual_pending":
      return {
        label: "待人工识别",
        className: "bg-kine-accent/18 text-kine-accent-text ring-kine-accent/45",
      };
    case "failed":
      return {
        label: "失败",
        className: "bg-kine-crimson/15 text-kine-crimson-text ring-kine-crimson/40",
      };
    default:
      return {
        label: status,
        className: "bg-kine-surface-2 text-kine-secondary ring-kine-line/14",
      };
  }
}

export function transferStatusMeta(status: string): {
  label: string;
  className: string;
} {
  switch (status) {
    case "linked":
      return {
        label: "硬链接成功",
        className: "bg-kine-sage/14 text-kine-sage-text ring-kine-sage/35",
      };
    case "manual_pending":
      return {
        label: "待人工识别",
        className: "bg-kine-accent/18 text-kine-accent-text ring-kine-accent/45",
      };
    case "failed":
      return {
        label: "整理失败",
        className: "bg-kine-crimson/15 text-kine-crimson-text ring-kine-crimson/40",
      };
    default:
      return {
        label: status,
        className: "bg-kine-surface-2 text-kine-secondary ring-kine-line/14",
      };
  }
}

export function episodeStatusMeta(status: string): {
  label: string;
  className: string;
  padClass: string;
} {
  switch (status) {
    case "in_emby":
      return {
        label: "Emby 已有",
        className: "bg-kine-sage/16 text-kine-sage-text ring-kine-sage/35",
        padClass: "bg-kine-sage text-kine-on-sage font-bold border-kine-sage",
      };
    case "organized":
      return {
        label: "已硬链入库",
        className: "bg-kine-sage/10 text-kine-sage-text ring-kine-sage/30",
        padClass: "bg-kine-sage/18 text-kine-sage-text border-kine-sage/45",
      };
    case "downloading":
      return {
        label: "下载中",
        className: "bg-kine-accent/18 text-kine-accent-text ring-kine-accent/45",
        padClass: "bg-kine-accent text-kine-on-accent font-bold border-kine-accent animate-pulse",
      };
    case "missing":
    default:
      return {
        label: "缺失",
        className: "bg-kine-surface-2 text-kine-muted ring-kine-line/12",
        padClass: "bg-transparent text-kine-faint border-dashed border-kine-line/20",
      };
  }
}

export function subscriptionStatusMeta(status: string): {
  label: string;
  className: string;
} {
  switch (status) {
    case "active":
      return {
        label: "追新中",
        className: "bg-kine-accent/15 text-kine-accent-text ring-kine-accent/38",
      };
    case "paused":
      return {
        label: "已暂停",
        className: "bg-kine-surface-2 text-kine-muted ring-kine-line/16",
      };
    case "completed":
      return {
        label: "已完成",
        className: "bg-kine-sage/14 text-kine-sage-text ring-kine-sage/35",
      };
    default:
      return {
        label: status,
        className: "bg-kine-surface-2 text-kine-secondary ring-kine-line/14",
      };
  }
}
