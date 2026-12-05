import {
  Link,
  Outlet,
  createRootRoute,
  createRoute,
  createRouter,
} from "@tanstack/react-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Compass,
  Film,
  Globe,
  HardDrive,
  LayoutDashboard,
  LogOut,
  Radio,
  Settings,
} from "lucide-react";
import { api } from "./api/client";
import { AuthPage } from "./pages/AuthPage";
import { DashboardPage } from "./pages/DashboardPage";
import { DiscoverPage } from "./pages/DiscoverPage";
import { SettingsPage, type SettingsTab } from "./pages/SettingsPage";
import { SitesPage } from "./pages/SitesPage";
import { SubscriptionsPage } from "./pages/SubscriptionsPage";
import { TransfersPage, type TransfersTab } from "./pages/TransfersPage";

function AppShell() {
  const queryClient = useQueryClient();
  const { data: auth, isLoading } = useQuery({
    queryKey: ["auth-status"],
    queryFn: api.authStatus,
    retry: false,
  });

  const logoutMutation = useMutation({
    mutationFn: api.logout,
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ["auth-status"] });
      queryClient.clear();
    },
  });

  if (isLoading) {
    return (
      <div className="min-h-screen flex items-center justify-center bg-slate-950 text-sm text-slate-400">
        正在连接 Kine...
      </div>
    );
  }

  if (!auth || !auth.authenticated) {
    return <AuthPage initialized={auth?.initialized ?? false} />;
  }

  const navItems = [
    { to: "/" as const, label: "总览", icon: LayoutDashboard },
    { to: "/discover" as const, label: "发现与选种", icon: Compass },
    { to: "/subscriptions" as const, label: "订阅追踪", icon: Radio },
    { to: "/transfers" as const, label: "下载与整理", icon: HardDrive },
    { to: "/sites" as const, label: "站点管理", icon: Globe },
    { to: "/settings" as const, label: "系统设置", icon: Settings },
  ];

  return (
    <div className="min-h-screen flex bg-slate-950 text-slate-100">
      <aside className="flex w-56 shrink-0 flex-col border-r border-slate-800 bg-slate-900/60">
        <div className="flex items-center gap-2.5 border-b border-slate-800 px-5 py-4">
          <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-indigo-500/15 text-indigo-400 ring-1 ring-indigo-500/30">
            <Film className="h-4 w-4" />
          </div>
          <div>
            <div className="text-sm font-semibold tracking-tight text-white">Kine</div>
            <div className="text-[11px] text-slate-500">v1.0 · Rust PT</div>
          </div>
        </div>

        <nav className="flex-1 space-y-1 p-3">
          {navItems.map((item) => {
            const Icon = item.icon;
            return (
              <Link
                key={item.to}
                to={item.to}
                activeProps={{
                  className:
                    "bg-indigo-500/15 text-indigo-300 ring-1 ring-indigo-500/30",
                }}
                inactiveProps={{
                  className: "text-slate-400 hover:bg-slate-800/70 hover:text-slate-200",
                }}
                className="flex items-center gap-2.5 rounded-lg px-3 py-2 text-sm font-medium transition"
              >
                <Icon className="h-4 w-4" />
                {item.label}
              </Link>
            );
          })}
        </nav>

        <div className="border-t border-slate-800 p-3">
          <div className="flex items-center justify-between rounded-lg bg-slate-950/60 px-3 py-2">
            <span className="truncate text-xs font-medium text-slate-300">
              {auth.username}
            </span>
            <button
              type="button"
              title="退出登录"
              onClick={() => logoutMutation.mutate()}
              className="text-slate-400 transition hover:text-rose-400"
            >
              <LogOut className="h-4 w-4" />
            </button>
          </div>
        </div>
      </aside>

      <main className="flex-1 overflow-y-auto p-6 lg:p-8">
        <Outlet />
      </main>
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
  component: DiscoverPage,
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
