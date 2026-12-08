import { useEffect, useMemo, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import {
  ArrowRight,
  Compass,
  Globe,
  HardDrive,
  LayoutDashboard,
  Moon,
  Radio,
  Rss,
  Search,
  Settings,
  SlidersHorizontal,
  Sun,
  Wrench,
  X,
} from "lucide-react";
import type { MediaType, SubscriptionWithEpisodes } from "../api/client";
import { useTheme } from "../lib/theme";
import { MediaPoster } from "./MediaPoster";

interface CommandPaletteProps {
  open: boolean;
  onClose: () => void;
  subscriptions: SubscriptionWithEpisodes[];
}

export function CommandPalette({ open, onClose, subscriptions }: CommandPaletteProps) {
  const navigate = useNavigate();
  const { theme, toggleTheme } = useTheme();
  const [query, setQuery] = useState("");

  useEffect(() => {
    if (!open) {
      setQuery("");
      return;
    }
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  const trimmed = query.trim();
  const lower = trimmed.toLowerCase();

  const matchingSubs = useMemo(() => {
    if (!lower) return subscriptions.slice(0, 5);
    return subscriptions
      .filter(
        (s) =>
          s.title.toLowerCase().includes(lower) ||
          (s.original_title ?? "").toLowerCase().includes(lower) ||
          (s.imdb_id ?? "").toLowerCase().includes(lower) ||
          String(s.tmdb_id).includes(lower),
      )
      .slice(0, 6);
  }, [subscriptions, lower]);

  const quickRoutes = useMemo(() => {
    const all = [
      {
        id: "theme",
        label: theme === "dark" ? "切换为浅色主题（纸墨精密台）" : "切换为深色主题（暗房精密台）",
        hint: "切换外观 · 暖宣纸浅色 / 暖炭黑暗房",
        icon: theme === "dark" ? Sun : Moon,
        go: () => toggleTheme(),
      },
      {
        id: "overview",
        label: "01 · 放映总览",
        hint: "站点健康、追更矩阵与站内告警",
        icon: LayoutDashboard,
        go: () => navigate({ to: "/" }),
      },
      {
        id: "discover",
        label: "02 · 发现与多站选种",
        hint: "TMDB 搜片 + 多站打分明细",
        icon: Compass,
        go: () => navigate({ to: "/discover" }),
      },
      {
        id: "subscriptions",
        label: "03 · 订阅追更追踪",
        hint: "逐集状态矩阵与 Emby 防重",
        icon: Radio,
        go: () => navigate({ to: "/subscriptions" }),
      },
      {
        id: "transfers",
        label: "04 · 下载与硬链整理",
        hint: "Transmission 轮询与硬链接入库",
        icon: HardDrive,
        go: () => navigate({ to: "/transfers", search: { tab: "downloads" } }),
      },
      {
        id: "pending",
        label: "待人工识别队列",
        hint: "人工确认 TMDB ID 并触发硬链",
        icon: Wrench,
        go: () => navigate({ to: "/transfers", search: { tab: "pending" } }),
      },
      {
        id: "sites",
        label: "05 · PT 站点与 CookieCloud",
        hint: "M-Team / NexusPHP TOML 与数据采集",
        icon: Globe,
        go: () => navigate({ to: "/sites" }),
      },
      {
        id: "scoring",
        label: "选种硬过滤与打分档位",
        hint: "配置分辨率、官组、促销与 H&R 规则",
        icon: SlidersHorizontal,
        go: () => navigate({ to: "/settings", search: { tab: "scoring" } }),
      },
      {
        id: "settings",
        label: "06 · 系统设置",
        hint: "代理池、TMDB/Emby、命名模板与下载器",
        icon: Settings,
        go: () => navigate({ to: "/settings", search: { tab: "general" } }),
      },
    ];
    if (!lower) return all.slice(0, 7);
    return all.filter(
      (r) => r.label.toLowerCase().includes(lower) || r.hint.toLowerCase().includes(lower),
    );
  }, [lower, navigate, theme, toggleTheme]);

  if (!open) return null;

  const triggerTmdbSearch = () => {
    if (!trimmed) return;
    void navigate({
      to: "/discover",
      search: { tab: "tmdb", q: trimmed },
    });
    onClose();
  };

  const triggerRssSearch = () => {
    if (!trimmed) return;
    void navigate({
      to: "/discover",
      search: { tab: "rss", q: trimmed },
    });
    onClose();
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center px-4 pt-16 sm:pt-24 backdrop-blur-sm"
      style={{ backgroundColor: "var(--kine-overlay)" }}
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="w-full max-w-xl overflow-hidden rounded border border-kine-line/18 bg-kine-surface text-kine-body shadow-2xl">
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (trimmed) {
              triggerTmdbSearch();
            }
          }}
          className="flex items-center gap-3 border-b border-kine-line/12 bg-kine-dock px-4 py-3.5"
        >
          <Search className="h-4 w-4 shrink-0 text-kine-accent" />
          <input
            type="text"
            autoFocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="输入片名搜 TMDB / 本地 RSS，或快速跳转模块 / 切换主题..."
            className="flex-1 bg-transparent text-sm text-kine-ink placeholder:text-kine-faint outline-none"
          />
          {query && (
            <button
              type="button"
              onClick={() => setQuery("")}
              className="font-tech text-[10px] text-kine-muted hover:text-kine-ink"
            >
              清空
            </button>
          )}
          <button
            type="button"
            onClick={onClose}
            aria-label="关闭命令面板"
            className="rounded p-1 text-kine-muted hover:bg-kine-surface-active hover:text-kine-ink"
          >
            <X className="h-4 w-4" />
          </button>
        </form>

        <div className="max-h-[68vh] divide-y divide-kine-line/10 overflow-y-auto">
          {trimmed && (
            <div className="p-2">
              <div className="px-2.5 py-1 font-tech text-[10px] uppercase tracking-[0.2em] text-kine-accent-text">
                即时搜片
              </div>
              <button
                type="button"
                onClick={triggerTmdbSearch}
                className="flex w-full items-center justify-between gap-3 rounded px-2.5 py-2.5 text-left transition hover:bg-kine-surface-active"
              >
                <span className="flex items-center gap-2.5 text-xs text-kine-ink">
                  <Compass className="h-4 w-4 text-kine-accent" />
                  <span>
                    在 TMDB 检索并聚合多站选种：
                    <strong className="ml-1 font-medium text-kine-accent-text">「{trimmed}」</strong>
                  </span>
                </span>
                <span className="font-tech text-[10px] text-kine-muted">ENTER ↵</span>
              </button>
              <button
                type="button"
                onClick={triggerRssSearch}
                className="flex w-full items-center justify-between gap-3 rounded px-2.5 py-2.5 text-left transition hover:bg-kine-surface-active"
              >
                <span className="flex items-center gap-2.5 text-xs text-kine-body">
                  <Rss className="h-4 w-4 text-kine-sage" />
                  <span>
                    零风控检索本地 SQLite RSS 缓存：
                    <strong className="ml-1 font-medium text-kine-sage-text">「{trimmed}」</strong>
                  </span>
                </span>
                <ArrowRight className="h-3.5 w-3.5 text-kine-muted" />
              </button>
            </div>
          )}

          {matchingSubs.length > 0 && (
            <div className="p-2">
              <div className="px-2.5 py-1 font-tech text-[10px] uppercase tracking-[0.2em] text-kine-muted">
                在追片单与收藏
              </div>
              {matchingSubs.map((sub) => (
                <button
                  key={sub.id}
                  type="button"
                  onClick={() => {
                    const mt: MediaType = sub.media_type === "tv" ? "tv" : "movie";
                    void navigate({
                      to: "/discover",
                      search: {
                        tab: "tmdb",
                        tmdbId: sub.tmdb_id,
                        mediaType: mt,
                        ...(mt === "tv" ? { season: sub.season_number ?? 0 } : {}),
                      },
                    });
                    onClose();
                  }}
                  className="flex w-full items-center justify-between gap-3 rounded px-2.5 py-2 text-left transition hover:bg-kine-surface-active"
                >
                  <div className="flex min-w-0 items-center gap-3">
                    <div className="h-10 w-7 shrink-0 overflow-hidden rounded-[2px] border border-kine-line/15 bg-kine-surface">
                      <MediaPoster
                        title={sub.title}
                        originalTitle={sub.original_title}
                        year={sub.year}
                        mediaType={sub.media_type}
                        posterPath={sub.poster_path}
                        size="w185"
                        compact
                        className="h-full w-full"
                      />
                    </div>
                    <div className="min-w-0">
                      <div className="font-editorial truncate text-sm text-kine-ink">
                        {sub.title}
                        {sub.year && (
                          <span className="ml-1.5 font-tech text-[10px] text-kine-muted">
                            ({sub.year})
                          </span>
                        )}
                      </div>
                      <div className="truncate font-tech text-[10px] text-kine-muted">
                        TMDB #{sub.tmdb_id}
                        {sub.imdb_id ? ` · ${sub.imdb_id}` : ""}
                      </div>
                    </div>
                  </div>
                  <span className="shrink-0 font-tech text-[10px] text-kine-accent-text">
                    选种 →
                  </span>
                </button>
              ))}
            </div>
          )}

          {quickRoutes.length > 0 && (
            <div className="p-2">
              <div className="px-2.5 py-1 font-tech text-[10px] uppercase tracking-[0.2em] text-kine-muted">
                工作区与快捷操作
              </div>
              {quickRoutes.map((route) => {
                const Icon = route.icon;
                return (
                  <button
                    key={route.id}
                    type="button"
                    onClick={() => {
                      void route.go();
                      onClose();
                    }}
                    className="flex w-full items-center justify-between gap-3 rounded px-2.5 py-2 text-left transition hover:bg-kine-surface-active"
                  >
                    <div className="flex items-center gap-2.5">
                      <Icon className="h-3.5 w-3.5 text-kine-secondary" />
                      <div>
                        <div className="text-xs font-medium text-kine-ink">{route.label}</div>
                        <div className="text-[11px] text-kine-muted">{route.hint}</div>
                      </div>
                    </div>
                    <ArrowRight className="h-3.5 w-3.5 text-kine-faint" />
                  </button>
                );
              })}
            </div>
          )}
        </div>

        <div className="flex items-center justify-between border-t border-kine-line/12 bg-kine-dock px-4 py-2 font-tech text-[10px] text-kine-muted">
          <span>KINE COMMAND DECK</span>
          <span>ESC 关闭 · ENTER 搜索</span>
        </div>
      </div>
    </div>
  );
}
