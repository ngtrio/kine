import { useMemo } from "react";
import { Link } from "@tanstack/react-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  createColumnHelper,
  flexRender,
  getCoreRowModel,
  useReactTable,
} from "@tanstack/react-table";
import {
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  Globe,
  HardDrive,
  Radio,
  ShieldAlert,
  Sparkles,
  Wrench,
} from "lucide-react";
import { api, type SystemEvent } from "../api/client";
import { Badge } from "../components/Badge";
import { formatBytes, formatNumber, formatRatio, healthMeta } from "../lib/format";

const columnHelper = createColumnHelper<SystemEvent>();

export function DashboardPage() {
  const queryClient = useQueryClient();
  const { data, isLoading, error } = useQuery({
    queryKey: ["dashboard"],
    queryFn: api.dashboard,
    refetchInterval: 30_000,
  });

  const { data: sites = [] } = useQuery({
    queryKey: ["sites"],
    queryFn: api.listSites,
    refetchInterval: 60_000,
  });

  const ackMutation = useMutation({
    mutationFn: (id: number) => api.ackEvent(id),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
  });

  const siteTotals = useMemo(() => {
    let uploaded = 0;
    let downloaded = 0;
    let bonus = 0;
    let hrActive = 0;
    let seedingCount = 0;
    for (const s of sites) {
      if (s.latest_stats) {
        uploaded += s.latest_stats.uploaded_bytes;
        downloaded += s.latest_stats.downloaded_bytes;
        bonus += s.latest_stats.bonus;
        hrActive += s.latest_stats.hr_active_count;
        seedingCount += s.latest_stats.seeding_count;
      }
    }
    return { uploaded, downloaded, bonus, hrActive, seedingCount };
  }, [sites]);

  const columns = useMemo(
    () => [
      columnHelper.accessor("level", {
        header: "级别",
        cell: (info) => {
          const val = info.getValue();
          const style =
            val === "error"
              ? "bg-rose-500/15 text-rose-300 ring-rose-500/30"
              : val === "warn"
                ? "bg-amber-500/15 text-amber-300 ring-amber-500/30"
                : "bg-sky-500/15 text-sky-300 ring-sky-500/30";
          return (
            <span
              className={`inline-flex rounded-md px-2 py-0.5 text-xs font-medium uppercase ring-1 ${style}`}
            >
              {val}
            </span>
          );
        },
      }),
      columnHelper.accessor("category", {
        header: "模块",
        cell: (info) => (
          <span className="font-mono text-xs text-slate-400">{info.getValue()}</span>
        ),
      }),
      columnHelper.accessor("title", {
        header: "事件",
        cell: (info) => (
          <div>
            <div className="font-medium text-slate-100">{info.getValue()}</div>
            <div className="text-xs text-slate-400">{info.row.original.message}</div>
          </div>
        ),
      }),
      columnHelper.accessor("created_at", {
        header: "时间",
        cell: (info) => (
          <span className="font-mono text-xs text-slate-400">
            {info.getValue().replace("T", " ").replace("Z", "")}
          </span>
        ),
      }),
      columnHelper.display({
        id: "actions",
        header: "状态",
        cell: (info) => {
          const ev = info.row.original;
          if (ev.acknowledged) {
            return (
              <span className="inline-flex items-center gap-1 text-xs text-emerald-400">
                <CheckCircle2 className="h-3.5 w-3.5" />
                已读
              </span>
            );
          }
          return (
            <button
              type="button"
              onClick={() => ackMutation.mutate(ev.id)}
              disabled={ackMutation.isPending}
              className="rounded-md border border-slate-700 px-2.5 py-1 text-xs text-slate-200 transition hover:border-indigo-500 hover:text-indigo-300"
            >
              确认
            </button>
          );
        },
      }),
    ],
    [ackMutation],
  );

  const table = useReactTable({
    data: data?.recent_events ?? [],
    columns,
    getCoreRowModel: getCoreRowModel(),
  });

  if (isLoading) {
    return <div className="text-sm text-slate-400">正在加载系统总览...</div>;
  }
  if (error || !data) {
    return (
      <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 p-4 text-sm text-rose-300">
        加载总览失败
      </div>
    );
  }

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-semibold text-white">总览面板</h2>
          <p className="text-xs text-slate-400">
            私人 PT 影视自动化控制台 · 多站选种、Transmission 联动、同盘硬链入库与站内告警中心
          </p>
        </div>
        <span
          className={`inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-xs font-medium ring-1 ${
            data.proxy_configured
              ? "bg-emerald-500/10 text-emerald-300 ring-emerald-500/30"
              : "bg-slate-800 text-slate-300 ring-slate-700"
          }`}
        >
          <Sparkles className="h-3.5 w-3.5" />
          {data.proxy_configured ? "HTTP/SOCKS5 代理已启用" : "仅直连模式"}
        </span>
      </div>

      {/* Pending Manual Queue Quick Callout */}
      {data.counts.manual_pending > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-amber-500/35 bg-amber-500/10 px-4 py-3">
          <div className="flex items-center gap-2.5 text-sm text-amber-200">
            <Wrench className="h-4 w-4 shrink-0 text-amber-400" />
            <span>
              当前有 <strong className="font-mono text-white">{data.counts.manual_pending}</strong>{" "}
              个低置信度下载文件等待人工确认 TMDB ID 并触发硬链接入库。
            </span>
          </div>
          <Link
            to="/transfers"
            search={{ tab: "pending" }}
            className="inline-flex items-center gap-1 rounded-lg bg-amber-500/20 px-3 py-1.5 text-xs font-medium text-amber-200 ring-1 ring-amber-500/40 transition hover:bg-amber-500/30"
          >
            前往处理队列
            <ArrowRight className="h-3.5 w-3.5" />
          </Link>
        </div>
      )}

      {/* KPI Cards with Quick Links */}
      <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <Link
          to="/sites"
          className="group rounded-xl border border-slate-800 bg-slate-900/70 p-4 transition hover:border-indigo-500/50"
        >
          <div className="flex items-center justify-between">
            <span className="text-xs font-medium text-slate-400">已启用站点</span>
            <Globe className="h-4 w-4 text-indigo-400" />
          </div>
          <div className="mt-2 text-2xl font-semibold text-white">
            {data.counts.sites_enabled} / {data.counts.sites_total}
          </div>
          <div className="mt-1 flex items-center justify-between text-xs text-slate-500">
            <span>管理站点与 CookieCloud</span>
            <ArrowRight className="h-3.5 w-3.5 opacity-60 transition group-hover:translate-x-0.5 group-hover:text-indigo-400" />
          </div>
        </Link>

        <Link
          to="/subscriptions"
          className="group rounded-xl border border-slate-800 bg-slate-900/70 p-4 transition hover:border-indigo-500/50"
        >
          <div className="flex items-center justify-between">
            <span className="text-xs font-medium text-slate-400">活跃订阅</span>
            <Radio className="h-4 w-4 text-indigo-400" />
          </div>
          <div className="mt-2 text-2xl font-semibold text-white">
            {data.counts.subscriptions_active}
          </div>
          <div className="mt-1 flex items-center justify-between text-xs text-slate-500">
            <span>{data.counts.scoring_profiles} 套选种打分档位</span>
            <ArrowRight className="h-3.5 w-3.5 opacity-60 transition group-hover:translate-x-0.5 group-hover:text-indigo-400" />
          </div>
        </Link>

        <Link
          to="/transfers"
          search={{ tab: "pending" }}
          className="group rounded-xl border border-slate-800 bg-slate-900/70 p-4 transition hover:border-amber-500/50"
        >
          <div className="flex items-center justify-between">
            <span className="text-xs font-medium text-slate-400">待人工识别队列</span>
            <HardDrive
              className={`h-4 w-4 ${
                data.counts.manual_pending > 0 ? "text-amber-400" : "text-indigo-400"
              }`}
            />
          </div>
          <div
            className={`mt-2 text-2xl font-semibold ${
              data.counts.manual_pending > 0 ? "text-amber-300" : "text-white"
            }`}
          >
            {data.counts.manual_pending}
          </div>
          <div className="mt-1 flex items-center justify-between text-xs text-slate-500">
            <span>进入人工纠错与入库历史</span>
            <ArrowRight className="h-3.5 w-3.5 opacity-60 transition group-hover:translate-x-0.5 group-hover:text-amber-400" />
          </div>
        </Link>

        <Link
          to="/settings"
          search={{ tab: "scoring" }}
          className="group rounded-xl border border-slate-800 bg-slate-900/70 p-4 transition hover:border-indigo-500/50"
        >
          <div className="flex items-center justify-between">
            <span className="text-xs font-medium text-slate-400">未读告警</span>
            <AlertTriangle
              className={`h-4 w-4 ${
                data.counts.unacked_alerts > 0 ? "text-rose-400" : "text-indigo-400"
              }`}
            />
          </div>
          <div
            className={`mt-2 text-2xl font-semibold ${
              data.counts.unacked_alerts > 0 ? "text-rose-300" : "text-white"
            }`}
          >
            {data.counts.unacked_alerts}
          </div>
          <div className="mt-1 flex items-center justify-between text-xs text-slate-500">
            <span>{data.proxy_configured ? "代理池已就绪" : "当前直连模式"}</span>
            <ArrowRight className="h-3.5 w-3.5 opacity-60 transition group-hover:translate-x-0.5 group-hover:text-indigo-400" />
          </div>
        </Link>
      </div>

      {/* Sites Summary Panel */}
      <div className="rounded-xl border border-slate-800 bg-slate-900/70 p-4">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-slate-800/80 pb-3">
          <div className="flex items-center gap-2">
            <Globe className="h-4 w-4 text-indigo-400" />
            <h3 className="text-sm font-medium text-white">站点健康与数据摘要</h3>
          </div>
          <div className="flex flex-wrap items-center gap-4 text-xs">
            <span className="font-mono text-emerald-300">
              ↑ {formatBytes(siteTotals.uploaded)}
            </span>
            <span className="font-mono text-slate-400">
              ↓ {formatBytes(siteTotals.downloaded)}
            </span>
            <span className="font-mono text-amber-300">
              魔力 {formatNumber(siteTotals.bonus)}
            </span>
            <span className="font-mono text-slate-300">
              做种 {siteTotals.seedingCount}
            </span>
            {siteTotals.hrActive > 0 && (
              <Badge className="bg-rose-500/15 text-rose-300 ring-rose-500/35">
                <ShieldAlert className="h-3 w-3" /> 活跃 HR {siteTotals.hrActive}
              </Badge>
            )}
            <Link
              to="/sites"
              className="inline-flex items-center gap-1 text-indigo-400 hover:text-indigo-300"
            >
              管理全部 <ArrowRight className="h-3.5 w-3.5" />
            </Link>
          </div>
        </div>

        {sites.length === 0 ? (
          <div className="py-5 text-center text-xs text-slate-500">
            暂未接入 PT 站点，前往{" "}
            <Link to="/sites" className="text-indigo-400 underline-offset-2 hover:underline">
              站点管理
            </Link>{" "}
            配置 M-Team 或 NexusPHP 大站
          </div>
        ) : (
          <div className="mt-3 grid gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
            {sites.map((site) => {
              const hm = healthMeta(site.health_status);
              return (
                <Link
                  key={site.id}
                  to="/sites"
                  className="flex items-center justify-between rounded-lg border border-slate-800/90 bg-slate-950/50 px-3 py-2.5 transition hover:border-slate-700"
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-1.5">
                      <span className={`h-2 w-2 shrink-0 rounded-full ${hm.dotClass}`} />
                      <span className="truncate text-xs font-medium text-slate-100">
                        {site.name}
                      </span>
                    </div>
                    <div className="mt-0.5 font-mono text-[11px] text-slate-500">
                      {site.latest_stats
                        ? `↑${formatBytes(site.latest_stats.uploaded_bytes)} · R ${formatRatio(site.latest_stats.ratio)}`
                        : hm.label}
                    </div>
                  </div>
                  {site.latest_stats && site.latest_stats.hr_active_count > 0 && (
                    <Badge className="shrink-0 bg-rose-500/15 text-rose-300 ring-rose-500/30">
                      HR {site.latest_stats.hr_active_count}
                    </Badge>
                  )}
                </Link>
              );
            })}
          </div>
        )}
      </div>

      {/* System Events & Alerts TanStack Table */}
      <div className="rounded-xl border border-slate-800 bg-slate-900/70">
        <div className="border-b border-slate-800 px-5 py-3.5">
          <h3 className="text-sm font-medium text-white">系统事件与站内告警中心</h3>
        </div>
        <div className="overflow-x-auto">
          <table className="w-full text-left text-sm">
            <thead className="border-b border-slate-800 bg-slate-950/40 text-xs text-slate-400">
              {table.getHeaderGroups().map((hg) => (
                <tr key={hg.id}>
                  {hg.headers.map((header) => (
                    <th key={header.id} className="px-5 py-3 font-medium">
                      {flexRender(header.column.columnDef.header, header.getContext())}
                    </th>
                  ))}
                </tr>
              ))}
            </thead>
            <tbody className="divide-y divide-slate-800/70">
              {table.getRowModel().rows.length === 0 ? (
                <tr>
                  <td colSpan={5} className="px-5 py-8 text-center text-xs text-slate-500">
                    暂无事件记录
                  </td>
                </tr>
              ) : (
                table.getRowModel().rows.map((row) => (
                  <tr key={row.id} className="hover:bg-slate-800/30">
                    {row.getVisibleCells().map((cell) => (
                      <td key={cell.id} className="px-5 py-3 align-top">
                        {flexRender(cell.column.columnDef.cell, cell.getContext())}
                      </td>
                    ))}
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>
      </div>
    </div>
  );
}
