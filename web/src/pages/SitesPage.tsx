import { useMemo, useState } from "react";
import { Link } from "@tanstack/react-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  createColumnHelper,
  flexRender,
  getCoreRowModel,
  getSortedRowModel,
  type SortingState,
  useReactTable,
} from "@tanstack/react-table";
import {
  Activity,
  AlertTriangle,
  ArrowUpDown,
  BarChart3,
  Check,
  Cloud,
  Copy,
  Edit3,
  FolderSync,
  Globe,
  KeyRound,
  Lock,
  Plus,
  RefreshCw,
  ShieldAlert,
  Trash2,
  Wifi,
} from "lucide-react";
import {
  api,
  type CreateSiteInput,
  type SiteTemplateSummary,
  type SiteView,
  type UpdateSitePatch,
} from "../api/client";
import { Badge } from "../components/Badge";
import { Modal } from "../components/Modal";
import {
  extractErrorMessage,
  formatBytes,
  formatDateTime,
  formatNumber,
  formatRatio,
  healthMeta,
} from "../lib/format";

const columnHelper = createColumnHelper<SiteView>();

interface SiteFormState {
  code: string;
  name: string;
  engine: string;
  template_id: string;
  domain: string;
  rss_url: string;
  cookie: string;
  api_key: string;
  passkey: string;
  clear_cookie: boolean;
  clear_api_key: boolean;
  clear_passkey: boolean;
  use_proxy: boolean;
  rate_limit_ms: number;
  priority: number;
  allow_hr: boolean;
  enabled: boolean;
}

const DEFAULT_FORM: SiteFormState = {
  code: "",
  name: "",
  engine: "nexusphp",
  template_id: "",
  domain: "",
  rss_url: "",
  cookie: "",
  api_key: "",
  passkey: "",
  clear_cookie: false,
  clear_api_key: false,
  clear_passkey: false,
  use_proxy: false,
  rate_limit_ms: 2500,
  priority: 0,
  allow_hr: false,
  enabled: true,
};

export function SitesPage() {
  const queryClient = useQueryClient();
  const [sorting, setSorting] = useState<SortingState>([]);
  const [copiedEndpoint, setCopiedEndpoint] = useState(false);
  const [banner, setBanner] = useState<{ ok: boolean; text: string } | null>(null);
  const [testingSiteId, setTestingSiteId] = useState<number | null>(null);
  const [syncingStatsId, setSyncingStatsId] = useState<number | null>(null);

  const [modalOpen, setModalOpen] = useState(false);
  const [editingSite, setEditingSite] = useState<SiteView | null>(null);
  const [form, setForm] = useState<SiteFormState>(DEFAULT_FORM);
  const [formError, setFormError] = useState<string | null>(null);

  const { data: sites = [], isLoading, error } = useQuery({
    queryKey: ["sites"],
    queryFn: api.listSites,
  });

  const { data: templates = [] } = useQuery({
    queryKey: ["site-templates"],
    queryFn: api.listSiteTemplates,
  });

  const { data: settings } = useQuery({
    queryKey: ["settings"],
    queryFn: api.getSettings,
  });

  const cookieCloudEndpoint =
    typeof window !== "undefined" ? `${window.location.origin}/cookiecloud` : "/cookiecloud";

  const copyEndpoint = async () => {
    try {
      await navigator.clipboard.writeText(cookieCloudEndpoint);
      setCopiedEndpoint(true);
      setTimeout(() => setCopiedEndpoint(false), 1800);
    } catch {
      setBanner({ ok: false, text: "复制失败，请手动选中复制 CookieCloud 地址" });
    }
  };

  const syncCookieCloudMutation = useMutation({
    mutationFn: api.syncCookieCloud,
    onSuccess: async (res) => {
      const matched =
        res.matched_sites.length > 0 ? res.matched_sites.join(", ") : "无匹配站点";
      setBanner({
        ok: true,
        text: `CookieCloud 同步完成：更新 ${res.updated_count} 个站点（${matched}）`,
      });
      await queryClient.invalidateQueries({ queryKey: ["sites"] });
    },
    onError: (err) => setBanner({ ok: false, text: extractErrorMessage(err, "CookieCloud 同步失败") }),
  });

  const reloadTemplatesMutation = useMutation({
    mutationFn: api.reloadSiteTemplates,
    onSuccess: async (res) => {
      setBanner({ ok: true, text: `TOML 站点模板热重载完成，共加载 ${res.loaded} 个模板` });
      await queryClient.invalidateQueries({ queryKey: ["site-templates"] });
    },
    onError: (err) => setBanner({ ok: false, text: extractErrorMessage(err, "模板热重载失败") }),
  });

  const testSiteMutation = useMutation({
    mutationFn: async (site: SiteView) => {
      setTestingSiteId(site.id);
      const res = await api.testSite(site.id);
      return { site, res };
    },
    onSuccess: async ({ site, res }) => {
      setBanner({
        ok: res.ok,
        text: `${site.name} 连通性检测${res.ok ? "通过" : "失败"}：${res.message}（${res.latency_ms}ms）`,
      });
      await queryClient.invalidateQueries({ queryKey: ["sites"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => setBanner({ ok: false, text: extractErrorMessage(err, "连通性测试失败") }),
    onSettled: () => setTestingSiteId(null),
  });

  const syncStatsMutation = useMutation({
    mutationFn: async (site: SiteView) => {
      setSyncingStatsId(site.id);
      const stats = await api.syncSiteStats(site.id);
      return { site, stats };
    },
    onSuccess: async ({ site, stats }) => {
      setBanner({
        ok: true,
        text: `${site.name} 数据采集成功：上传 ${formatBytes(stats.uploaded_bytes)} · 分享率 ${formatRatio(stats.ratio)} · 魔力 ${formatNumber(stats.bonus)} · 做种 ${stats.seeding_count}`,
      });
      await queryClient.invalidateQueries({ queryKey: ["sites"] });
      await queryClient.invalidateQueries({ queryKey: ["sites-stats"] });
    },
    onError: (err) => setBanner({ ok: false, text: extractErrorMessage(err, "站点数据同步失败") }),
    onSettled: () => setSyncingStatsId(null),
  });

  const deleteSiteMutation = useMutation({
    mutationFn: (id: number) => api.deleteSite(id),
    onSuccess: async () => {
      setBanner({ ok: true, text: "站点已删除" });
      await queryClient.invalidateQueries({ queryKey: ["sites"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => setBanner({ ok: false, text: extractErrorMessage(err, "删除站点失败") }),
  });

  const saveSiteMutation = useMutation({
    mutationFn: async () => {
      const code = form.code.trim().toLowerCase();
      const name = form.name.trim();
      const domain = form.domain.trim();
      if (!code || !name || !domain) {
        throw new Error("请填写站点代码、站点名称与站点域名");
      }

      if (!editingSite) {
        const input: CreateSiteInput = {
          code,
          name,
          engine: form.engine,
          template_id: form.engine === "nexusphp" && form.template_id ? form.template_id : null,
          domain,
          rss_url: form.rss_url.trim() ? form.rss_url.trim() : null,
          use_proxy: form.use_proxy,
          rate_limit_ms: Math.max(500, Number(form.rate_limit_ms) || 2500),
          priority: Number(form.priority) || 0,
          allow_hr: form.allow_hr,
          enabled: form.enabled,
        };
        if (form.cookie.trim()) input.cookie = form.cookie.trim();
        if (form.api_key.trim()) input.api_key = form.api_key.trim();
        if (form.passkey.trim()) input.passkey = form.passkey.trim();
        return api.createSite(input);
      }

      const patch: UpdateSitePatch = {
        code,
        name,
        engine: form.engine,
        template_id: form.engine === "nexusphp" ? form.template_id : "",
        domain,
        rss_url: form.rss_url.trim(),
        use_proxy: form.use_proxy,
        rate_limit_ms: Math.max(500, Number(form.rate_limit_ms) || 2500),
        priority: Number(form.priority) || 0,
        allow_hr: form.allow_hr,
        enabled: form.enabled,
      };
      if (form.clear_cookie) {
        patch.cookie = "";
      } else if (form.cookie.trim()) {
        patch.cookie = form.cookie.trim();
      }
      if (form.clear_api_key) {
        patch.api_key = "";
      } else if (form.api_key.trim()) {
        patch.api_key = form.api_key.trim();
      }
      if (form.clear_passkey) {
        patch.passkey = "";
      } else if (form.passkey.trim()) {
        patch.passkey = form.passkey.trim();
      }
      return api.updateSite(editingSite.id, patch);
    },
    onSuccess: async (saved) => {
      setModalOpen(false);
      setEditingSite(null);
      setFormError(null);
      setBanner({
        ok: true,
        text: editingSite ? `已更新站点「${saved.name}」` : `已添加站点「${saved.name}」`,
      });
      await queryClient.invalidateQueries({ queryKey: ["sites"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => setFormError(extractErrorMessage(err, "保存站点失败")),
  });

  const openCreateModal = () => {
    setEditingSite(null);
    setForm(DEFAULT_FORM);
    setFormError(null);
    setModalOpen(true);
  };

  const openEditModal = (site: SiteView) => {
    setEditingSite(site);
    setForm({
      code: site.code,
      name: site.name,
      engine: site.engine,
      template_id: site.template_id ?? "",
      domain: site.domain,
      rss_url: site.rss_url ?? "",
      cookie: "",
      api_key: "",
      passkey: "",
      clear_cookie: false,
      clear_api_key: false,
      clear_passkey: false,
      use_proxy: site.use_proxy,
      rate_limit_ms: site.rate_limit_ms,
      priority: site.priority,
      allow_hr: site.allow_hr,
      enabled: site.enabled,
    });
    setFormError(null);
    setModalOpen(true);
  };

  const handleTemplateSelect = (templateId: string) => {
    const tpl: SiteTemplateSummary | undefined = templates.find((t) => t.id === templateId);
    setForm((prev) => {
      if (!tpl) {
        return { ...prev, template_id: templateId };
      }
      return {
        ...prev,
        template_id: tpl.id,
        engine: tpl.engine || "nexusphp",
        code: editingSite ? prev.code : tpl.id,
        name: editingSite ? prev.name : tpl.name,
        domain: editingSite && prev.domain ? prev.domain : tpl.default_domain,
      };
    });
  };

  const totals = useMemo(() => {
    let uploaded = 0;
    let downloaded = 0;
    let bonus = 0;
    let seedingCount = 0;
    let hrActive = 0;
    let healthy = 0;
    for (const s of sites) {
      if (s.health_status === "healthy" || s.health_status === "ok") healthy += 1;
      if (s.latest_stats) {
        uploaded += s.latest_stats.uploaded_bytes;
        downloaded += s.latest_stats.downloaded_bytes;
        bonus += s.latest_stats.bonus;
        seedingCount += s.latest_stats.seeding_count;
        hrActive += s.latest_stats.hr_active_count;
      }
    }
    return { uploaded, downloaded, bonus, seedingCount, hrActive, healthy };
  }, [sites]);

  const columns = useMemo(
    () => [
      columnHelper.accessor("name", {
        header: "站点 / 引擎",
        cell: (info) => {
          const site = info.row.original;
          return (
            <div className="min-w-[170px]">
              <div className="flex items-center gap-2">
                <span className="font-medium text-white">{site.name}</span>
                {!site.enabled && (
                  <Badge className="bg-slate-800 text-slate-400 ring-slate-700">已禁用</Badge>
                )}
              </div>
              <div className="mt-0.5 flex flex-wrap items-center gap-1.5 text-[11px] text-slate-400">
                <span className="font-mono text-slate-300">{site.code}</span>
                <span>·</span>
                <Badge
                  className={
                    site.engine === "mteam"
                      ? "bg-indigo-500/15 text-indigo-300 ring-indigo-500/30"
                      : "bg-slate-800 text-slate-300 ring-slate-700"
                  }
                >
                  {site.engine === "mteam" ? "M-Team v2" : `NexusPHP${site.template_id ? ` · ${site.template_id}` : ""}`}
                </Badge>
              </div>
              <div className="mt-0.5 truncate font-mono text-[11px] text-slate-500">
                {site.domain}
              </div>
            </div>
          );
        },
      }),
      columnHelper.accessor("health_status", {
        header: "健康与凭据",
        cell: (info) => {
          const site = info.row.original;
          const hm = healthMeta(site.health_status);
          return (
            <div className="min-w-[150px] space-y-1.5">
              <div className="flex items-center gap-1.5">
                <Badge className={hm.className} title={site.last_error ?? undefined}>
                  <span className={`h-1.5 w-1.5 rounded-full ${hm.dotClass}`} />
                  {hm.label}
                </Badge>
                {site.last_checked_at && (
                  <span className="font-mono text-[10px] text-slate-500">
                    {formatDateTime(site.last_checked_at).slice(5, 16)}
                  </span>
                )}
              </div>
              {site.last_error && (
                <div
                  className="max-w-[200px] truncate text-[11px] text-rose-300/90"
                  title={site.last_error}
                >
                  {site.last_error}
                </div>
              )}
              <div className="flex flex-wrap gap-1">
                {site.has_api_key && (
                  <Badge className="bg-emerald-500/10 text-emerald-300 ring-emerald-500/25">
                    <KeyRound className="h-2.5 w-2.5" /> API Key
                  </Badge>
                )}
                {site.has_cookie && (
                  <Badge className="bg-emerald-500/10 text-emerald-300 ring-emerald-500/25">
                    <Lock className="h-2.5 w-2.5" /> Cookie
                  </Badge>
                )}
                {site.has_passkey && (
                  <Badge className="bg-sky-500/10 text-sky-300 ring-sky-500/25">Passkey</Badge>
                )}
                {!site.has_api_key && !site.has_cookie && (
                  <span className="text-[11px] text-amber-400">未配置认证凭据</span>
                )}
              </div>
            </div>
          );
        },
      }),
      columnHelper.accessor("priority", {
        header: "策略配置",
        cell: (info) => {
          const site = info.row.original;
          return (
            <div className="min-w-[130px] space-y-1 text-xs">
              <div className="flex flex-wrap gap-1">
                <Badge
                  className={
                    site.use_proxy
                      ? "bg-sky-500/15 text-sky-300 ring-sky-500/30"
                      : "bg-slate-800/80 text-slate-400 ring-slate-700"
                  }
                >
                  {site.use_proxy ? "走代理" : "直连"}
                </Badge>
                {site.allow_hr && (
                  <Badge className="bg-amber-500/15 text-amber-300 ring-amber-500/30">
                    HR 豁免
                  </Badge>
                )}
              </div>
              <div className="font-mono text-[11px] text-slate-400">
                限速 {site.rate_limit_ms}ms · 优先级 {site.priority}
              </div>
            </div>
          );
        },
      }),
      columnHelper.accessor((row) => row.latest_stats?.uploaded_bytes ?? -1, {
        id: "upload",
        header: "上传 / 下载",
        cell: (info) => {
          const st = info.row.original.latest_stats;
          if (!st) {
            return <span className="text-xs text-slate-500">暂无快照</span>;
          }
          return (
            <div className="min-w-[125px] font-mono text-xs">
              <div className="text-emerald-300">↑ {formatBytes(st.uploaded_bytes)}</div>
              <div className="text-slate-400">↓ {formatBytes(st.downloaded_bytes)}</div>
            </div>
          );
        },
      }),
      columnHelper.accessor((row) => row.latest_stats?.ratio ?? -1, {
        id: "ratio",
        header: "分享率 / 魔力",
        cell: (info) => {
          const st = info.row.original.latest_stats;
          if (!st) {
            return <span className="text-xs text-slate-500">—</span>;
          }
          return (
            <div className="min-w-[115px] font-mono text-xs">
              <div className="text-slate-100">R: {formatRatio(st.ratio)}</div>
              <div className="text-amber-300/90">魔力: {formatNumber(st.bonus)}</div>
            </div>
          );
        },
      }),
      columnHelper.accessor((row) => row.latest_stats?.hr_active_count ?? -1, {
        id: "seeding_hr",
        header: "做种 / HR",
        cell: (info) => {
          const st = info.row.original.latest_stats;
          if (!st) {
            return <span className="text-xs text-slate-500">—</span>;
          }
          return (
            <div className="min-w-[115px] space-y-1 text-xs">
              <div className="font-mono text-slate-300">
                {st.seeding_count} 种 ({formatBytes(st.seeding_bytes)})
              </div>
              {st.hr_active_count > 0 ? (
                <Badge className="bg-rose-500/15 text-rose-300 ring-rose-500/35">
                  <ShieldAlert className="h-3 w-3" /> HR {st.hr_active_count}
                </Badge>
              ) : (
                <span className="text-[11px] text-slate-500">无活跃 HR</span>
              )}
            </div>
          );
        },
      }),
      columnHelper.display({
        id: "actions",
        header: "操作",
        cell: (info) => {
          const site = info.row.original;
          const isTesting = testingSiteId === site.id;
          const isSyncing = syncingStatsId === site.id;
          return (
            <div className="flex flex-wrap items-center gap-1.5">
              <button
                type="button"
                disabled={isTesting}
                onClick={() => {
                  setBanner(null);
                  testSiteMutation.mutate(site);
                }}
                className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-950/70 px-2.5 py-1 text-xs text-slate-200 transition hover:border-indigo-500 hover:text-indigo-300 disabled:opacity-50"
              >
                <Wifi className={`h-3 w-3 ${isTesting ? "animate-pulse" : ""}`} />
                {isTesting ? "测试中" : "测试"}
              </button>
              <button
                type="button"
                disabled={isSyncing}
                onClick={() => {
                  setBanner(null);
                  syncStatsMutation.mutate(site);
                }}
                className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-950/70 px-2.5 py-1 text-xs text-slate-200 transition hover:border-emerald-500 hover:text-emerald-300 disabled:opacity-50"
              >
                <BarChart3 className={`h-3 w-3 ${isSyncing ? "animate-spin" : ""}`} />
                {isSyncing ? "采集中" : "同步数据"}
              </button>
              <button
                type="button"
                onClick={() => openEditModal(site)}
                title="编辑站点"
                className="rounded-md border border-slate-700 p-1.5 text-slate-300 transition hover:border-indigo-500 hover:text-indigo-300"
              >
                <Edit3 className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                onClick={() => {
                  if (window.confirm(`确定删除站点「${site.name}」？此操作会同时移除其缓存记录。`)) {
                    deleteSiteMutation.mutate(site.id);
                  }
                }}
                title="删除站点"
                className="rounded-md border border-slate-700 p-1.5 text-slate-400 transition hover:border-rose-500 hover:text-rose-300"
              >
                <Trash2 className="h-3.5 w-3.5" />
              </button>
            </div>
          );
        },
      }),
    ],
    [testingSiteId, syncingStatsId, testSiteMutation, syncStatsMutation, deleteSiteMutation],
  );

  const table = useReactTable({
    data: sites,
    columns,
    state: { sorting },
    onSortingChange: setSorting,
    getCoreRowModel: getCoreRowModel(),
    getSortedRowModel: getSortedRowModel(),
  });

  return (
    <div className="space-y-6">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-semibold text-white">PT 站点管理与运维</h2>
          <p className="text-xs text-slate-400">
            原生 M-Team API v2 与声明式 NexusPHP TOML 引擎 · 单站令牌桶限速防风控 · 凭据 AES-256-GCM 静态加密
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            disabled={reloadTemplatesMutation.isPending}
            onClick={() => {
              setBanner(null);
              reloadTemplatesMutation.mutate();
            }}
            className="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 bg-slate-900 px-3 py-2 text-xs font-medium text-slate-200 transition hover:border-indigo-500 hover:text-indigo-300 disabled:opacity-50"
          >
            <FolderSync
              className={`h-3.5 w-3.5 ${reloadTemplatesMutation.isPending ? "animate-spin" : ""}`}
            />
            热重载 TOML 模板 ({templates.length})
          </button>
          <button
            type="button"
            onClick={openCreateModal}
            className="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3.5 py-2 text-xs font-medium text-white transition hover:bg-indigo-500"
          >
            <Plus className="h-4 w-4" />
            添加站点
          </button>
        </div>
      </div>

      {/* CookieCloud Setup Banner */}
      <div className="rounded-xl border border-indigo-500/25 bg-gradient-to-r from-indigo-950/40 via-slate-900/90 to-slate-900/90 p-4">
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="space-y-1.5">
            <div className="flex flex-wrap items-center gap-2">
              <Cloud className="h-4 w-4 text-indigo-400" />
              <span className="text-sm font-medium text-white">CookieCloud 自动凭据同步</span>
              <Badge className="bg-indigo-500/15 text-indigo-300 ring-indigo-500/30">
                {settings?.cookiecloud_mode === "external" ? "外部拉取模式" : "内置服务端模式"}
              </Badge>
            </div>
            <p className="text-xs text-slate-400">
              在浏览器 CookieCloud 扩展中填入下方服务器地址与 UUID/密码，即可自动匹配域名同步 NexusPHP Cookie 并提取 Passkey。
            </p>
            <div className="flex flex-wrap items-center gap-2 pt-0.5">
              <code className="rounded-md border border-slate-700/80 bg-slate-950 px-2.5 py-1 font-mono text-xs text-indigo-300">
                {cookieCloudEndpoint}
              </code>
              <button
                type="button"
                onClick={copyEndpoint}
                className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-900 px-2 py-1 text-[11px] text-slate-300 transition hover:border-indigo-500 hover:text-white"
              >
                {copiedEndpoint ? <Check className="h-3 w-3 text-emerald-400" /> : <Copy className="h-3 w-3" />}
                {copiedEndpoint ? "已复制" : "复制地址"}
              </button>
              {settings?.cookiecloud_uuid && (
                <span className="font-mono text-[11px] text-slate-400">
                  UUID: <span className="text-slate-200">{settings.cookiecloud_uuid}</span>
                </span>
              )}
              <Link
                to="/settings"
                search={{ tab: "general" }}
                className="text-[11px] text-indigo-400 underline-offset-2 hover:underline"
              >
                修改 CookieCloud 密钥
              </Link>
            </div>
          </div>

          <button
            type="button"
            disabled={syncCookieCloudMutation.isPending}
            onClick={() => {
              setBanner(null);
              syncCookieCloudMutation.mutate();
            }}
            className="inline-flex shrink-0 items-center gap-1.5 rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white transition hover:bg-indigo-500 disabled:opacity-50"
          >
            <RefreshCw
              className={`h-3.5 w-3.5 ${syncCookieCloudMutation.isPending ? "animate-spin" : ""}`}
            />
            {syncCookieCloudMutation.isPending ? "正在同步..." : "立即同步 CookieCloud"}
          </button>
        </div>
      </div>

      {/* Operation feedback */}
      {banner && (
        <div
          className={`flex items-center justify-between gap-3 rounded-lg border px-4 py-2.5 text-xs ${
            banner.ok
              ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300"
              : "border-rose-500/30 bg-rose-500/10 text-rose-300"
          }`}
        >
          <span>{banner.text}</span>
          <button
            type="button"
            onClick={() => setBanner(null)}
            className="text-slate-400 hover:text-white"
          >
            关闭
          </button>
        </div>
      )}

      {/* Aggregate Stats Strip */}
      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <div className="rounded-xl border border-slate-800 bg-slate-900/70 p-4">
          <div className="flex items-center justify-between text-xs text-slate-400">
            <span>健康站点</span>
            <Activity className="h-4 w-4 text-emerald-400" />
          </div>
          <div className="mt-1.5 text-xl font-semibold text-white">
            {totals.healthy} / {sites.length}
          </div>
          <div className="mt-0.5 text-[11px] text-slate-500">
            已启用 {sites.filter((s) => s.enabled).length} 个 · 内置/外部模板 {templates.length} 套
          </div>
        </div>
        <div className="rounded-xl border border-slate-800 bg-slate-900/70 p-4">
          <div className="flex items-center justify-between text-xs text-slate-400">
            <span>累计上传 / 下载</span>
            <Globe className="h-4 w-4 text-indigo-400" />
          </div>
          <div className="mt-1.5 font-mono text-lg font-semibold text-emerald-300">
            ↑ {formatBytes(totals.uploaded)}
          </div>
          <div className="mt-0.5 font-mono text-[11px] text-slate-400">
            ↓ {formatBytes(totals.downloaded)}
          </div>
        </div>
        <div className="rounded-xl border border-slate-800 bg-slate-900/70 p-4">
          <div className="flex items-center justify-between text-xs text-slate-400">
            <span>全站总魔力 / 做种</span>
            <BarChart3 className="h-4 w-4 text-amber-400" />
          </div>
          <div className="mt-1.5 font-mono text-lg font-semibold text-amber-300">
            {formatNumber(totals.bonus)}
          </div>
          <div className="mt-0.5 text-[11px] text-slate-400">
            当前总做种数：{totals.seedingCount}
          </div>
        </div>
        <div className="rounded-xl border border-slate-800 bg-slate-900/70 p-4">
          <div className="flex items-center justify-between text-xs text-slate-400">
            <span>活跃 H&amp;R 告警</span>
            <AlertTriangle
              className={`h-4 w-4 ${totals.hrActive > 0 ? "text-rose-400" : "text-slate-500"}`}
            />
          </div>
          <div
            className={`mt-1.5 text-xl font-semibold ${
              totals.hrActive > 0 ? "text-rose-300" : "text-white"
            }`}
          >
            {totals.hrActive}
          </div>
          <div className="mt-0.5 text-[11px] text-slate-500">
            {totals.hrActive > 0 ? "请注意保种时长避免违规" : "当前无未达标 HR 考核"}
          </div>
        </div>
      </div>

      {/* Sites TanStack Table */}
      <div className="rounded-xl border border-slate-800 bg-slate-900/70">
        <div className="flex items-center justify-between border-b border-slate-800 px-5 py-3.5">
          <h3 className="text-sm font-medium text-white">站点列表与数据快照</h3>
          <span className="text-xs text-slate-500">共 {sites.length} 个站点</span>
        </div>

        {isLoading ? (
          <div className="p-8 text-center text-sm text-slate-400">正在加载站点列表...</div>
        ) : error ? (
          <div className="p-6 text-sm text-rose-300">
            加载站点失败：{extractErrorMessage(error)}
          </div>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm">
              <thead className="border-b border-slate-800 bg-slate-950/40 text-xs text-slate-400">
                {table.getHeaderGroups().map((hg) => (
                  <tr key={hg.id}>
                    {hg.headers.map((header) => {
                      const canSort = header.column.getCanSort();
                      return (
                        <th key={header.id} className="px-4 py-3 font-medium">
                          {canSort ? (
                            <button
                              type="button"
                              onClick={header.column.getToggleSortingHandler()}
                              className="inline-flex items-center gap-1 hover:text-slate-200"
                            >
                              {flexRender(header.column.columnDef.header, header.getContext())}
                              <ArrowUpDown className="h-3 w-3 opacity-60" />
                            </button>
                          ) : (
                            flexRender(header.column.columnDef.header, header.getContext())
                          )}
                        </th>
                      );
                    })}
                  </tr>
                ))}
              </thead>
              <tbody className="divide-y divide-slate-800/70">
                {table.getRowModel().rows.length === 0 ? (
                  <tr>
                    <td colSpan={7} className="px-5 py-12 text-center">
                      <p className="text-sm text-slate-400">尚未添加任何 PT 站点</p>
                      <button
                        type="button"
                        onClick={openCreateModal}
                        className="mt-3 inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3.5 py-2 text-xs font-medium text-white hover:bg-indigo-500"
                      >
                        <Plus className="h-3.5 w-3.5" /> 添加第一个站点
                      </button>
                    </td>
                  </tr>
                ) : (
                  table.getRowModel().rows.map((row) => (
                    <tr key={row.id} className="hover:bg-slate-800/30">
                      {row.getVisibleCells().map((cell) => (
                        <td key={cell.id} className="px-4 py-3.5 align-top">
                          {flexRender(cell.column.columnDef.cell, cell.getContext())}
                        </td>
                      ))}
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
        )}
      </div>

      {/* Add / Edit Site Modal */}
      <Modal
        open={modalOpen}
        onClose={() => setModalOpen(false)}
        title={editingSite ? `编辑站点 · ${editingSite.name}` : "添加 PT 站点"}
        subtitle="支持 M-Team API v2 与声明式 NexusPHP TOML 模板；所有敏感凭据加密入库"
        footer={
          <>
            <button
              type="button"
              onClick={() => setModalOpen(false)}
              className="rounded-lg border border-slate-700 px-4 py-2 text-xs font-medium text-slate-300 hover:bg-slate-800"
            >
              取消
            </button>
            <button
              type="button"
              disabled={saveSiteMutation.isPending}
              onClick={() => {
                setFormError(null);
                saveSiteMutation.mutate();
              }}
              className="rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white hover:bg-indigo-500 disabled:opacity-50"
            >
              {saveSiteMutation.isPending ? "保存中..." : editingSite ? "保存修改" : "创建站点"}
            </button>
          </>
        }
      >
        <div className="space-y-4">
          {formError && (
            <div className="rounded-lg border border-rose-500/30 bg-rose-500/10 px-3.5 py-2 text-xs text-rose-300">
              {formError}
            </div>
          )}

          {/* Engine & Template */}
          <div className="grid gap-3.5 sm:grid-cols-2">
            <div>
              <label className="mb-1.5 block text-xs text-slate-300">站点引擎</label>
              <select
                value={form.engine}
                onChange={(e) => {
                  const nextEngine = e.target.value;
                  setForm((prev) => ({
                    ...prev,
                    engine: nextEngine,
                    template_id: nextEngine === "mteam" ? "" : prev.template_id,
                    code:
                      !editingSite && nextEngine === "mteam" && !prev.code ? "mteam" : prev.code,
                    name:
                      !editingSite && nextEngine === "mteam" && !prev.name ? "M-Team" : prev.name,
                    domain:
                      !editingSite && nextEngine === "mteam" && !prev.domain
                        ? "https://api.m-team.cc"
                        : prev.domain,
                  }));
                }}
                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 focus:border-indigo-500 focus:outline-none"
              >
                <option value="nexusphp">NexusPHP（TOML 声明式模板）</option>
                <option value="mteam">M-Team API v2（x-api-key）</option>
              </select>
            </div>

            <div>
              <label className="mb-1.5 block text-xs text-slate-300">
                TOML 站点模板{form.engine === "mteam" && "（M-Team 无需选择）"}
              </label>
              <select
                disabled={form.engine === "mteam"}
                value={form.template_id}
                onChange={(e) => handleTemplateSelect(e.target.value)}
                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 focus:border-indigo-500 focus:outline-none disabled:opacity-45"
              >
                <option value="">-- 选择内置 / 自定义模板 --</option>
                {templates.map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.name} ({t.id}) · {t.source === "custom" ? "自定义覆盖" : "内置"}
                  </option>
                ))}
              </select>
            </div>
          </div>

          {/* Code, Name, Domain, RSS */}
          <div className="grid gap-3.5 sm:grid-cols-2">
            <div>
              <label className="mb-1.5 block text-xs text-slate-300">站点唯一标识（code）</label>
              <input
                type="text"
                placeholder="如 hdsky / mteam"
                value={form.code}
                onChange={(e) => setForm({ ...form, code: e.target.value })}
                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
              />
            </div>
            <div>
              <label className="mb-1.5 block text-xs text-slate-300">显示名称</label>
              <input
                type="text"
                placeholder="如 HDSky / M-Team"
                value={form.name}
                onChange={(e) => setForm({ ...form, name: e.target.value })}
                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
              />
            </div>
            <div className="sm:col-span-2">
              <label className="mb-1.5 block text-xs text-slate-300">站点域名 / API 基址</label>
              <input
                type="text"
                placeholder="https://hdsky.me 或 https://api.m-team.cc"
                value={form.domain}
                onChange={(e) => setForm({ ...form, domain: e.target.value })}
                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
              />
            </div>
            <div className="sm:col-span-2">
              <label className="mb-1.5 block text-xs text-slate-300">
                自定义 RSS 订阅地址（可选，留空按模板与 Passkey 自动拼装）
              </label>
              <input
                type="text"
                placeholder="https://example.com/torrentrss.php?rows=50&passkey=..."
                value={form.rss_url}
                onChange={(e) => setForm({ ...form, rss_url: e.target.value })}
                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
              />
            </div>
          </div>

          {/* Rate limit, Priority & Toggles */}
          <div className="grid gap-3.5 sm:grid-cols-2">
            <div>
              <label className="mb-1.5 block text-xs text-slate-300">单站限速间隔（ms）</label>
              <input
                type="number"
                min={500}
                step={250}
                value={form.rate_limit_ms}
                onChange={(e) => setForm({ ...form, rate_limit_ms: Number(e.target.value) })}
                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-indigo-500 focus:outline-none"
              />
            </div>
            <div>
              <label className="mb-1.5 block text-xs text-slate-300">站点优先级（选种加分权重）</label>
              <input
                type="number"
                value={form.priority}
                onChange={(e) => setForm({ ...form, priority: Number(e.target.value) })}
                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 focus:border-indigo-500 focus:outline-none"
              />
            </div>
          </div>

          <div className="grid gap-2.5 sm:grid-cols-3">
            <label className="flex cursor-pointer items-center justify-between rounded-lg border border-slate-800 bg-slate-950/60 px-3 py-2.5">
              <span className="text-xs text-slate-200">使用代理访问</span>
              <input
                type="checkbox"
                checked={form.use_proxy}
                onChange={(e) => setForm({ ...form, use_proxy: e.target.checked })}
                className="h-4 w-4 accent-indigo-500"
              />
            </label>
            <label className="flex cursor-pointer items-center justify-between rounded-lg border border-slate-800 bg-slate-950/60 px-3 py-2.5">
              <span className="text-xs text-slate-200">允许 H&amp;R 豁免</span>
              <input
                type="checkbox"
                checked={form.allow_hr}
                onChange={(e) => setForm({ ...form, allow_hr: e.target.checked })}
                className="h-4 w-4 accent-indigo-500"
              />
            </label>
            <label className="flex cursor-pointer items-center justify-between rounded-lg border border-slate-800 bg-slate-950/60 px-3 py-2.5">
              <span className="text-xs text-slate-200">启用该站点</span>
              <input
                type="checkbox"
                checked={form.enabled}
                onChange={(e) => setForm({ ...form, enabled: e.target.checked })}
                className="h-4 w-4 accent-indigo-500"
              />
            </label>
          </div>

          {/* Credentials */}
          <div className="space-y-3 rounded-xl border border-slate-800 bg-slate-950/50 p-4">
            <div className="text-xs font-medium text-slate-200">站点凭据（AES-256-GCM 静态加密）</div>

            <div>
              <label className="mb-1 flex items-center justify-between text-xs text-slate-400">
                <span>API Key{form.engine === "mteam" ? "（M-Team 必填）" : "（可选）"}</span>
                {editingSite?.has_api_key && (
                  <label className="inline-flex cursor-pointer items-center gap-1.5 text-[11px] text-emerald-400">
                    <Lock className="h-3 w-3" /> 已存储
                    <input
                      type="checkbox"
                      checked={form.clear_api_key}
                      onChange={(e) => setForm({ ...form, clear_api_key: e.target.checked })}
                      className="ml-1 accent-rose-500"
                    />
                    <span className="text-rose-300">清空</span>
                  </label>
                )}
              </label>
              <input
                type="password"
                disabled={form.clear_api_key}
                placeholder={
                  editingSite?.has_api_key ? "••••••••（留空保持不变）" : "输入站点 x-api-key"
                }
                value={form.api_key}
                onChange={(e) => setForm({ ...form, api_key: e.target.value })}
                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none disabled:opacity-40"
              />
            </div>

            <div>
              <label className="mb-1 flex items-center justify-between text-xs text-slate-400">
                <span>Cookie（NexusPHP 站点，亦可由 CookieCloud 自动同步）</span>
                {editingSite?.has_cookie && (
                  <label className="inline-flex cursor-pointer items-center gap-1.5 text-[11px] text-emerald-400">
                    <Lock className="h-3 w-3" /> 已存储
                    <input
                      type="checkbox"
                      checked={form.clear_cookie}
                      onChange={(e) => setForm({ ...form, clear_cookie: e.target.checked })}
                      className="ml-1 accent-rose-500"
                    />
                    <span className="text-rose-300">清空</span>
                  </label>
                )}
              </label>
              <textarea
                rows={2}
                disabled={form.clear_cookie}
                placeholder={
                  editingSite?.has_cookie ? "••••••••（留空保持不变）" : "c_secure_uid=...; c_secure_pass=..."
                }
                value={form.cookie}
                onChange={(e) => setForm({ ...form, cookie: e.target.value })}
                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none disabled:opacity-40"
              />
            </div>

            <div>
              <label className="mb-1 flex items-center justify-between text-xs text-slate-400">
                <span>Passkey（NexusPHP RSS / 下载，CookieCloud 同步时可自动提取）</span>
                {editingSite?.has_passkey && (
                  <label className="inline-flex cursor-pointer items-center gap-1.5 text-[11px] text-emerald-400">
                    <Lock className="h-3 w-3" /> 已存储
                    <input
                      type="checkbox"
                      checked={form.clear_passkey}
                      onChange={(e) => setForm({ ...form, clear_passkey: e.target.checked })}
                      className="ml-1 accent-rose-500"
                    />
                    <span className="text-rose-300">清空</span>
                  </label>
                )}
              </label>
              <input
                type="password"
                disabled={form.clear_passkey}
                placeholder={
                  editingSite?.has_passkey ? "••••••••（留空保持不变）" : "32 位 Passkey（可选）"
                }
                value={form.passkey}
                onChange={(e) => setForm({ ...form, passkey: e.target.value })}
                className="w-full rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 font-mono text-xs text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none disabled:opacity-40"
              />
            </div>
          </div>
        </div>
      </Modal>
    </div>
  );
}
