import { useEffect, useMemo, useState } from "react";
import {
  Link,
  Outlet,
  createRootRoute,
  createRoute,
  createRouter,
  useNavigate,
} from "@tanstack/react-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Command, LogOut, Moon, Plus, Search, Sun } from "lucide-react";
import { api, type MediaType } from "./api/client";
import { CommandPalette } from "./components/CommandPalette";
import { MediaPoster } from "./components/MediaPoster";
import { formatBytes } from "./lib/format";
import { useTheme } from "./lib/theme";
import { AuthPage } from "./pages/AuthPage";
import { DashboardPage } from "./pages/DashboardPage";
import { DiscoverPage, type DiscoverTab } from "./pages/DiscoverPage";
import { SettingsPage, type SettingsTab } from "./pages/SettingsPage";
import { SitesPage } from "./pages/SitesPage";
import { SubscriptionsPage } from "./pages/SubscriptionsPage";
import { TransfersPage, type TransfersTab } from "./pages/TransfersPage";

function AppShell() {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const { theme, toggleTheme } = useTheme();
  const [commandOpen, setCommandOpen] = useState(false);

  const { data: auth, isLoading } = useQuery({
    queryKey: ["auth-status"],
    queryFn: api.authStatus,
    retry: false,
  });

  const authenticated = Boolean(auth?.authenticated);

  const { data: dash } = useQuery({
    queryKey: ["dashboard"],
    queryFn: api.dashboard,
    enabled: authenticated,
    refetchInterval: 30_000,
  });

  const { data: sites = [] } = useQuery({
    queryKey: ["sites"],
    queryFn: api.listSites,
    enabled: authenticated,
    refetchInterval: 60_000,
  });

  const { data: subscriptions = [] } = useQuery({
    queryKey: ["subscriptions"],
    queryFn: api.listSubscriptions,
    enabled: authenticated,
    refetchInterval: 30_000,
  });

  const { data: downloads = [] } = useQuery({
    queryKey: ["downloads"],
    queryFn: api.listDownloads,
    enabled: authenticated,
    refetchInterval: 20_000,
  });

  const logoutMutation = useMutation({
    mutationFn: api.logout,
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ["auth-status"] });
      queryClient.clear();
    },
  });

  // Global Cmd+K / Ctrl+K shortcut for Command Palette
  useEffect(() => {
    if (!authenticated) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setCommandOpen((v) => !v);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [authenticated]);

  const telemetry = useMemo(() => {
    let uploaded = 0;
    let seeding = 0;
    let healthy = 0;
    for (const s of sites) {
      if (s.health_status === "healthy" || s.health_status === "ok") healthy += 1;
      if (s.latest_stats) {
        uploaded += s.latest_stats.uploaded_bytes;
        seeding += s.latest_stats.seeding_count;
      }
    }
    const activeDownloads = downloads.filter(
      (d) => d.status === "downloading" || d.status === "queued",
    ).length;
    return { uploaded, seeding, healthy, activeDownloads };
  }, [sites, downloads]);

  const dockSubs = useMemo(() => {
    const order: Record<string, number> = { active: 0, paused: 1, completed: 2 };
    return [...subscriptions].sort((a, b) => (order[a.status] ?? 9) - (order[b.status] ?? 9));
  }, [subscriptions]);

  if (isLoading) {
    return (
      <div className="flex min-h-screen items-center justify-center bg-kine-bg font-tech text-xs tracking-widest text-kine-muted">
        CONNECTING TO KINE...
      </div>
    );
  }

  if (!auth || !auth.authenticated) {
    return <AuthPage initialized={auth?.initialized ?? false} />;
  }

  const navItems = [
    { to: "/" as const, idx: "01", label: "总览" },
    { to: "/discover" as const, idx: "02", label: "选种" },
    { to: "/subscriptions" as const, idx: "03", label: "追更" },
    { to: "/transfers" as const, idx: "04", label: "整理" },
    { to: "/sites" as const, idx: "05", label: "站点" },
    { to: "/settings" as const, idx: "06", label: "设置" },
  ];

  const manualPending = dash?.counts.manual_pending ?? 0;

  return (
    <div className="min-h-screen bg-kine-bg text-kine-body">
      {/* Integrated Top Command Masthead */}
      <header className="sticky top-0 z-40 border-b border-kine-line/12 bg-kine-bg/92 backdrop-blur-md">
        <div className="flex h-13 items-center justify-between gap-3 px-4 lg:px-5">
          {/* Left: Brand + Numbered Architectural Nav */}
          <div className="flex min-w-0 items-center gap-4 xl:gap-6">
            <Link to="/" className="flex shrink-0 items-center gap-2.5">
              <span className="h-2.5 w-2.5 rounded-[1px] bg-kine-accent" />
              <span className="font-editorial text-xl font-semibold tracking-[0.12em] text-kine-ink">
                KINE
              </span>
            </Link>

            <nav className="hidden items-center gap-0.5 md:flex">
              {navItems.map((item) => (
                <Link
                  key={item.to}
                  to={item.to}
                  activeOptions={{ exact: item.to === "/" }}
                  activeProps={{
                    className:
                      "bg-kine-accent/14 text-kine-accent-text ring-1 ring-kine-accent/35",
                  }}
                  inactiveProps={{
                    className:
                      "text-kine-muted hover:bg-kine-surface-2 hover:text-kine-ink",
                  }}
                  className="flex items-center gap-1.5 rounded px-2.5 py-1.5 text-xs transition"
                >
                  <span className="font-tech text-[10px] opacity-65">{item.idx}</span>
                  <span className="font-medium">{item.label}</span>
                </Link>
              ))}
            </nav>
          </div>

          {/* Center: Integrated Cmd+K Quick Search Trigger */}
          <button
            type="button"
            onClick={() => setCommandOpen(true)}
            className="hidden min-w-[200px] max-w-sm flex-1 items-center justify-between rounded border border-kine-line/14 bg-kine-surface px-3 py-1.5 text-xs text-kine-muted transition hover:border-kine-accent/55 hover:text-kine-ink lg:flex"
          >
            <span className="flex items-center gap-2 truncate">
              <Search className="h-3.5 w-3.5 shrink-0 text-kine-accent" />
              <span className="truncate">搜 TMDB 影片、本地 RSS 或跳转...</span>
            </span>
            <span className="ml-2 inline-flex shrink-0 items-center gap-0.5 rounded bg-kine-bg px-1.5 py-0.5 font-tech text-[10px] text-kine-muted ring-1 ring-kine-line/12">
              <Command className="h-2.5 w-2.5" />K
            </span>
          </button>

          {/* Right: Live Telemetry + Theme Toggle + Pending Callout + Session */}
          <div className="flex shrink-0 items-center gap-2.5 font-tech text-[11px]">
            <button
              type="button"
              onClick={() => setCommandOpen(true)}
              title="快捷检索 (⌘K)"
              className="flex h-8 w-8 items-center justify-center rounded border border-kine-line/14 bg-kine-surface text-kine-accent lg:hidden"
            >
              <Search className="h-3.5 w-3.5" />
            </button>

            {telemetry.uploaded > 0 && (
              <span className="hidden text-kine-sage-text 2xl:inline">
                ↑ {formatBytes(telemetry.uploaded)}
              </span>
            )}
            {telemetry.seeding > 0 && (
              <span className="hidden text-kine-secondary 2xl:inline">
                {telemetry.seeding} SEED
              </span>
            )}

            <span
              title={dash?.proxy_configured ? "全局代理池已启用" : "仅直连模式"}
              className="hidden items-center gap-1.5 text-kine-secondary sm:inline-flex"
            >
              <span
                className={`h-1.5 w-1.5 rounded-full ${
                  dash?.proxy_configured ? "bg-kine-sage" : "bg-kine-faint"
                }`}
              />
              {dash?.proxy_configured ? "PROXY" : "DIRECT"}
            </span>

            {manualPending > 0 && (
              <Link
                to="/transfers"
                search={{ tab: "pending" }}
                className="rounded bg-kine-accent/16 px-2 py-0.5 text-kine-accent-text ring-1 ring-kine-accent/40 transition hover:bg-kine-accent/25"
              >
                待人工 {manualPending}
              </Link>
            )}

            {/* Theme Switcher */}
            <button
              type="button"
              onClick={toggleTheme}
              title={theme === "dark" ? "切换纸墨浅色主题" : "切换暗房深色主题"}
              aria-label={theme === "dark" ? "切换纸墨浅色主题" : "切换暗房深色主题"}
              className="inline-flex h-7 items-center gap-1.5 rounded border border-kine-line/14 bg-kine-surface px-2 text-kine-secondary transition hover:border-kine-accent/60 hover:text-kine-accent-text"
            >
              {theme === "dark" ? (
                <Sun className="h-3.5 w-3.5 text-kine-accent" />
              ) : (
                <Moon className="h-3.5 w-3.5 text-kine-accent" />
              )}
              <span className="hidden text-[10px] xl:inline">
                {theme === "dark" ? "浅色" : "暗房"}
              </span>
            </button>

            <div className="flex items-center gap-2 border-l border-kine-line/12 pl-2.5">
              <span className="hidden max-w-[80px] truncate text-kine-secondary sm:inline">
                {auth.username}
              </span>
              <button
                type="button"
                title="退出登录"
                onClick={() => logoutMutation.mutate()}
                className="rounded p-1 text-kine-muted transition hover:bg-kine-surface-active hover:text-kine-crimson-text"
              >
                <LogOut className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
        </div>

        {/* Mobile Compact Nav Strip */}
        <nav className="flex items-center gap-1 overflow-x-auto border-t border-kine-line/10 px-3 py-1.5 md:hidden">
          {navItems.map((item) => (
            <Link
              key={item.to}
              to={item.to}
              activeOptions={{ exact: item.to === "/" }}
              activeProps={{
                className: "bg-kine-accent/14 text-kine-accent-text ring-1 ring-kine-accent/35",
              }}
              inactiveProps={{
                className: "text-kine-muted",
              }}
              className="flex shrink-0 items-center gap-1 rounded px-2.5 py-1 text-xs"
            >
              <span className="font-tech text-[10px] opacity-65">{item.idx}</span>
              <span>{item.label}</span>
            </Link>
          ))}
        </nav>
      </header>

      {/* Main Architectural Split: Persistent Left "Now Chasing" Cinema Poster Dock + Right Stage */}
      <div className="flex min-h-[calc(100vh-53px)]">
        <aside className="sticky top-[53px] hidden h-[calc(100vh-53px)] w-[272px] shrink-0 flex-col border-r border-kine-line/12 bg-kine-dock lg:flex">
          <div className="flex items-center justify-between border-b border-kine-line/10 px-4 py-3">
            <span className="font-tech text-[10px] uppercase tracking-[0.2em] text-kine-accent-text">
              NOW CHASING · 片单轨
            </span>
            <Link
              to="/discover"
              title="前往发现与选种"
              className="inline-flex items-center gap-1 rounded px-1.5 py-0.5 font-tech text-[10px] text-kine-muted transition hover:bg-kine-surface-active hover:text-kine-accent-text"
            >
              <Plus className="h-3 w-3" />
              <span>{dockSubs.length}</span>
            </Link>
          </div>

          <div className="flex-1 divide-y divide-kine-line/10 overflow-y-auto">
            {dockSubs.length === 0 ? (
              <div className="space-y-3 p-5 text-center">
                <div className="font-editorial text-sm text-kine-ink">暂无在追片单</div>
                <p className="text-[11px] leading-relaxed text-kine-muted">
                  按 ⌘K 或前往选种页搜索电影与连载剧集，订阅后将常驻在此片单轨。
                </p>
                <Link to="/discover" className="kine-btn-primary w-full py-1.5 text-[11px]">
                  去发现首部影片
                </Link>
              </div>
            ) : (
              dockSubs.map((sub) => {
                const epTotal = sub.episodes.length;
                const epDone = sub.episodes.filter(
                  (e) => e.status === "in_emby" || e.status === "organized",
                ).length;
                const pct =
                  epTotal > 0
                    ? Math.round((epDone / epTotal) * 100)
                    : sub.status === "completed"
                      ? 100
                      : 0;

                return (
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
                    }}
                    className="group flex w-full items-center gap-3 px-3.5 py-3 text-left transition hover:bg-kine-surface"
                  >
                    <div className="h-14 w-10 shrink-0 overflow-hidden rounded-[2px] border border-kine-line/16 bg-kine-surface p-0.5">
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
                    <div className="min-w-0 flex-1 space-y-1">
                      <div className="flex items-baseline justify-between gap-2">
                        <span className="font-editorial truncate text-sm text-kine-ink transition group-hover:text-kine-accent-text">
                          {sub.title}
                        </span>
                        <span className="shrink-0 font-tech text-[10px] text-kine-muted">
                          {sub.media_type === "tv"
                            ? sub.season_number != null
                              ? `S${String(sub.season_number).padStart(2, "0")}`
                              : "全季"
                            : (sub.year ?? "")}
                        </span>
                      </div>
                      <div className="truncate font-tech text-[10px] text-kine-muted">
                        {sub.original_title && sub.original_title !== sub.title
                          ? sub.original_title
                          : sub.media_type === "tv"
                            ? sub.season_number != null
                              ? `SEASON ${String(sub.season_number).padStart(2, "0")}`
                              : "TV SERIES"
                            : "FEATURE FILM"}
                      </div>
                      <div className="flex items-center gap-2 pt-0.5">
                        <div className="h-[3px] flex-1 bg-kine-track">
                          <div
                            className={`h-full transition-all ${
                              sub.status === "completed"
                                ? "bg-kine-sage"
                                : sub.status === "paused"
                                  ? "bg-kine-faint"
                                  : "bg-kine-accent"
                            }`}
                            style={{ width: `${Math.max(pct, sub.status === "active" ? 8 : 0)}%` }}
                          />
                        </div>
                        <span className="font-tech text-[9px] text-kine-secondary">
                          {epTotal > 0
                            ? `${epDone}/${epTotal}`
                            : sub.status === "completed"
                              ? "DONE"
                              : sub.status === "paused"
                                ? "PAUSE"
                                : "WAIT"}
                        </span>
                      </div>
                    </div>
                  </button>
                );
              })
            )}
          </div>

          {/* Dock Footer: Live Transmission & Tracker Heartbeat */}
          <div className="space-y-1.5 border-t border-kine-line/12 bg-kine-bg p-3.5 font-tech text-[10px]">
            <Link
              to="/transfers"
              search={{ tab: "downloads" }}
              className="flex items-center justify-between text-kine-secondary transition hover:text-kine-accent-text"
            >
              <span className="inline-flex items-center gap-1.5">
                <span
                  className={`h-1.5 w-1.5 rounded-full ${
                    telemetry.activeDownloads > 0
                      ? "bg-kine-accent animate-pulse"
                      : "bg-kine-sage"
                  }`}
                />
                TRANSMISSION
              </span>
              <span>
                {telemetry.activeDownloads > 0
                  ? `${telemetry.activeDownloads} 下载中`
                  : `${downloads.length} 任务`}
              </span>
            </Link>
            <Link
              to="/sites"
              className="flex items-center justify-between text-kine-muted transition hover:text-kine-ink"
            >
              <span>PT TRACKERS</span>
              <span>
                {telemetry.healthy}/{sites.length} OK
              </span>
            </Link>
          </div>
        </aside>

        {/* Right Precision Stage */}
        <main className="min-w-0 flex-1 overflow-x-clip">
          <Outlet />
        </main>
      </div>

      <CommandPalette
        open={commandOpen}
        onClose={() => setCommandOpen(false)}
        subscriptions={subscriptions}
      />
    </div>
  );
}

const rootRoute = createRootRoute({
  component: AppShell,
});

const dashboardRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/",
  component: DashboardPage,
});

const discoverRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/discover",
  validateSearch: (
    search: Record<string, unknown>,
  ): {
    tab?: DiscoverTab;
    q?: string;
    tmdbId?: number;
    mediaType?: MediaType;
    season?: number;
  } => {
    const out: {
      tab?: DiscoverTab;
      q?: string;
      tmdbId?: number;
      mediaType?: MediaType;
      season?: number;
    } = {};
    if (search.tab === "tmdb" || search.tab === "rss") out.tab = search.tab;
    if (typeof search.q === "string" && search.q.trim()) out.q = search.q;
    const tid = Number(search.tmdbId);
    if (Number.isInteger(tid) && tid > 0) out.tmdbId = tid;
    if (search.mediaType === "movie" || search.mediaType === "tv") {
      out.mediaType = search.mediaType;
    }
    if (search.season !== undefined && search.season !== null && search.season !== "") {
      const sn = Number(search.season);
      if (Number.isInteger(sn) && sn >= 0) out.season = sn;
    }
    return out;
  },
  component: function DiscoverRouteComponent() {
    const { tab, q, tmdbId, mediaType, season } = discoverRoute.useSearch();
    return (
      <DiscoverPage
        initialTab={tab}
        initialQuery={q}
        initialTmdbId={tmdbId}
        initialMediaType={mediaType}
        initialSeason={season}
      />
    );
  },
});

const subscriptionsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/subscriptions",
  component: SubscriptionsPage,
});

const transfersRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/transfers",
  validateSearch: (search: Record<string, unknown>): { tab?: TransfersTab } => {
    const t = search.tab;
    if (t === "downloads" || t === "transfers" || t === "pending") {
      return { tab: t };
    }
    return {};
  },
  component: function TransfersRouteComponent() {
    const { tab } = transfersRoute.useSearch();
    return <TransfersPage initialTab={tab ?? "downloads"} />;
  },
});

const sitesRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/sites",
  component: SitesPage,
});

const settingsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/settings",
  validateSearch: (search: Record<string, unknown>): { tab?: SettingsTab } => {
    const t = search.tab;
    if (t === "general" || t === "downloaders" || t === "scoring") {
      return { tab: t };
    }
    return {};
  },
  component: function SettingsRouteComponent() {
    const { tab } = settingsRoute.useSearch();
    return <SettingsPage initialTab={tab ?? "general"} />;
  },
});

const routeTree = rootRoute.addChildren([
  dashboardRoute,
  discoverRoute,
  subscriptionsRoute,
  transfersRoute,
  sitesRoute,
  settingsRoute,
]);

export const router = createRouter({ routeTree });

declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}
