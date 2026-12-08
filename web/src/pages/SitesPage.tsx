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
  ArrowUpDown,
  BarChart3,
  Check,
  Cloud,
  Copy,
  Edit3,
  ExternalLink,
  FolderSync,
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
import { ConfirmModal } from "../components/ConfirmModal";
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

function isApiTokenEngine(engine: string): boolean {
  return engine === "mteam" || engine === "piggo";
}

function engineBadgeLabel(
  engine: string,
  templateId?: string | null,
  siteCode?: string | null,
): string {
  if (engine === "mteam") return "API V2";
  if (engine === "piggo") return "LAB API";
  const tpl = templateId?.trim();
  const code = siteCode?.trim();
  if (tpl && (!code || tpl.toLowerCase() !== code.toLowerCase())) {
    return `NEXUSPHP · ${tpl}`;
  }
  return "NEXUSPHP";
}

function templateEngineShortLabel(engine: string): string {
  if (engine === "mteam") return "API v2";
  if (engine === "piggo") return "Lab API";
  return "NexusPHP";
}

function siteHomeUrl(domain: string, engine: string): string | null {
  const raw = domain.trim();
  if (!raw) return null;
  const candidate = /^https?:\/\//i.test(raw) ? raw : `https://${raw}`;
  try {
    const url = new URL(candidate);
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    const host = url.hostname.toLowerCase();
    if (engine === "mteam" && host.startsWith("api.m-team.")) {
      url.hostname = host.replace(/^api\./, "kp.");
    } else if (engine === "piggo" && host === "api.piggo.me") {
      url.hostname = "piggo.me";
    }
    return url.origin + (url.pathname === "/" ? "" : url.pathname);
  } catch {
    return null;
  }
}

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
  const [deletingSite, setDeletingSite] = useState<SiteView | null>(null);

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
      setDeletingSite(null);
      setBanner({ ok: true, text: "站点已删除" });
      await queryClient.invalidateQueries({ queryKey: ["sites"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => {
      setDeletingSite(null);
      setBanner({ ok: false, text: extractErrorMessage(err, "删除站点失败") });
    },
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
          template_id: form.template_id ? form.template_id : null,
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
        template_id: form.template_id,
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
      template_id:
        site.template_id ?? (isApiTokenEngine(site.engine) ? site.engine : ""),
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

  const hasSelectedTemplateInList =
    !form.template_id || templates.some((t) => t.id === form.template_id);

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
          const siteUrl = siteHomeUrl(site.domain, site.engine);
          return (
            <div className="min-w-[170px]">
              <div className="flex items-center gap-2">
                {siteUrl ? (
                  <a
                    href={siteUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    title={siteUrl}
                    className="group inline-flex items-center gap-1.5 font-medium text-kine-ink transition hover:text-kine-accent-text"
                  >
                    <span>{site.name}</span>
                    <ExternalLink className="h-3 w-3 shrink-0 text-kine-faint transition group-hover:text-kine-accent" />
                  </a>
                ) : (
                  <span className="font-medium text-kine-ink">{site.name}</span>
                )}
                {!site.enabled && (
                  <Badge className="bg-kine-surface-2 text-kine-muted ring-kine-line/10">已禁用</Badge>
                )}
              </div>
              <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
                <Badge
                  className={
                    isApiTokenEngine(site.engine)
                      ? "bg-kine-accent/14 text-kine-accent-text ring-kine-accent/35 font-tech"
                      : "bg-kine-surface-2 text-kine-secondary ring-kine-line/14 font-tech"
                  }
                >
                  {engineBadgeLabel(site.engine, site.template_id, site.code)}
                </Badge>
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
            <div className="min-w-[155px] space-y-1.5">
              <div className="flex items-center gap-1.5">
                <Badge className={hm.className} title={site.last_error ?? undefined}>
                  <span className={`h-1.5 w-1.5 rounded-[1px] ${hm.dotClass}`} />
                  {hm.label}
                </Badge>
                {site.last_checked_at && (
                  <span className="font-tech text-[10px] text-kine-faint">
                    {formatDateTime(site.last_checked_at).slice(5, 16)}
                  </span>
                )}
              </div>
              {site.last_error && (
                <div
                  className="max-w-[200px] truncate text-[11px] text-kine-crimson-text"
                  title={site.last_error}
                >
                  {site.last_error}
                </div>
              )}
              <div className="flex flex-wrap gap-1">
                {site.has_api_key && (
                  <Badge className="bg-kine-sage/10 text-kine-sage-text ring-kine-sage/28 font-tech">
                    <KeyRound className="h-2.5 w-2.5" /> API KEY
                  </Badge>
                )}
                {site.has_cookie && (
                  <Badge className="bg-kine-sage/10 text-kine-sage-text ring-kine-sage/28 font-tech">
                    <Lock className="h-2.5 w-2.5" /> COOKIE
                  </Badge>
                )}
                {site.has_passkey && (
                  <Badge className="bg-kine-surface-2 text-kine-secondary ring-kine-line/15 font-tech">
                    PASSKEY
                  </Badge>
                )}
                {!site.has_api_key && !site.has_cookie && (
                  <span className="text-[11px] text-kine-accent">未配置认证凭据</span>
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
                      ? "bg-kine-steel/14 text-kine-steel-text ring-kine-steel/35"
                      : "bg-kine-surface-2 text-kine-muted ring-kine-line/12"
                  }
                >
                  {site.use_proxy ? "走代理" : "直连"}
                </Badge>
                {site.allow_hr && (
                  <Badge className="bg-kine-accent/14 text-kine-accent-text ring-kine-accent/35">
                    HR 豁免
                  </Badge>
                )}
              </div>
              <div className="font-tech text-[10px] text-kine-muted">
                限速 {site.rate_limit_ms}ms · 权重 {site.priority}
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
            return <span className="text-xs text-kine-faint">暂无快照</span>;
          }
          return (
            <div className="min-w-[125px] font-tech text-xs">
              <div className="text-kine-sage">↑ {formatBytes(st.uploaded_bytes)}</div>
              <div className="text-kine-muted">↓ {formatBytes(st.downloaded_bytes)}</div>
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
            return <span className="text-xs text-kine-faint">—</span>;
          }
          return (
            <div className="min-w-[115px] font-tech text-xs">
              <div className="text-kine-ink">R {formatRatio(st.ratio)}</div>
              <div className="text-kine-accent/90">魔力 {formatNumber(st.bonus)}</div>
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
            return <span className="text-xs text-kine-faint">—</span>;
          }
          return (
            <div className="min-w-[115px] space-y-1 text-xs">
              <div className="font-tech text-kine-secondary">
                {st.seeding_count} 种 ({formatBytes(st.seeding_bytes)})
              </div>
              {st.hr_active_count > 0 ? (
                <Badge className="bg-kine-crimson/18 text-kine-crimson-text ring-kine-crimson/40 font-tech">
                  <ShieldAlert className="h-3 w-3" /> HR {st.hr_active_count}
                </Badge>
              ) : (
                <span className="text-[11px] text-kine-faint">无活跃 HR</span>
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
                className="kine-btn-ghost px-2.5 py-1 text-[11px]"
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
                className="kine-btn-ghost px-2.5 py-1 text-[11px]"
              >
                <BarChart3 className={`h-3 w-3 ${isSyncing ? "animate-spin" : ""}`} />
                {isSyncing ? "采集中" : "同步"}
              </button>
              <button
                type="button"
                onClick={() => openEditModal(site)}
                title="编辑站点"
                className="rounded border border-kine-line/14 p-1.5 text-kine-secondary transition hover:border-kine-accent hover:text-kine-accent-text"
              >
                <Edit3 className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                onClick={() => setDeletingSite(site)}
                title="删除站点"
                className="rounded border border-kine-line/14 p-1.5 text-kine-muted transition hover:border-kine-crimson hover:text-kine-crimson-text"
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
    <div className="divide-y divide-kine-line/10">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3 bg-kine-surface px-5 py-4">
        <div>
          <div className="font-tech text-[10px] uppercase tracking-[0.22em] text-kine-accent">
            04 // TRACKER NODES &amp; COOKIECLOUD
          </div>
          <h2 className="mt-0.5 font-editorial text-xl text-kine-ink">PT 站点管理与运维</h2>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            disabled={reloadTemplatesMutation.isPending}
            onClick={() => {
              setBanner(null);
              reloadTemplatesMutation.mutate();
            }}
            className="kine-btn-ghost py-2"
          >
            <FolderSync
              className={`h-3.5 w-3.5 ${reloadTemplatesMutation.isPending ? "animate-spin" : ""}`}
            />
            热重载 TOML 模板 ({templates.length})
          </button>
          <button type="button" onClick={openCreateModal} className="kine-btn-primary py-2">
            <Plus className="h-4 w-4" />
            添加站点
          </button>
        </div>
      </div>

      {/* Flush 4-Cell Site Telemetry Strip */}
      <div className="grid grid-cols-2 divide-x divide-y divide-kine-line/10 bg-kine-surface sm:grid-cols-4 sm:divide-y-0">
        <div className="px-5 py-4">
          <div className="font-tech text-[10px] uppercase tracking-[0.18em] text-kine-muted">
            健康站点
          </div>
          <div className="mt-1.5 font-tech text-2xl font-semibold text-kine-ink">
            {totals.healthy}
            <span className="text-base text-kine-faint"> / {sites.length}</span>
          </div>
          <div className="mt-0.5 font-tech text-[10px] text-kine-faint">
            已启用 {sites.filter((s) => s.enabled).length} · 模板 {templates.length} 套
          </div>
        </div>
        <div className="px-5 py-4">
          <div className="font-tech text-[10px] uppercase tracking-[0.18em] text-kine-muted">
            累计上传 / 下载
          </div>
          <div className="mt-1.5 font-tech text-2xl font-semibold text-kine-sage">
            {formatBytes(totals.uploaded)}
          </div>
          <div className="mt-0.5 font-tech text-[10px] text-kine-faint">
            ↓ {formatBytes(totals.downloaded)}
          </div>
        </div>
        <div className="px-5 py-4">
          <div className="font-tech text-[10px] uppercase tracking-[0.18em] text-kine-muted">
            全站总魔力 / 做种
          </div>
          <div className="mt-1.5 font-tech text-2xl font-semibold text-kine-accent">
            {formatNumber(totals.bonus)}
          </div>
          <div className="mt-0.5 font-tech text-[10px] text-kine-faint">
            当前总做种数 {totals.seedingCount}
          </div>
        </div>
        <div className="px-5 py-4">
          <div className="font-tech text-[10px] uppercase tracking-[0.18em] text-kine-muted">
            活跃 H&amp;R 告警
          </div>
          <div
            className={`mt-1.5 font-tech text-2xl font-semibold ${
              totals.hrActive > 0 ? "text-kine-crimson-text" : "text-kine-ink"
            }`}
          >
            {totals.hrActive}
          </div>
          <div className="mt-0.5 font-tech text-[10px] text-kine-faint">
            {totals.hrActive > 0 ? "请注意保种时长避免违规" : "当前无未达标 HR 考核"}
          </div>
        </div>
      </div>

      {/* CookieCloud Setup Strip */}
      <div className="bg-kine-banner-warn px-5 py-4">
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="space-y-1.5">
            <div className="flex flex-wrap items-center gap-2">
              <Cloud className="h-4 w-4 text-kine-accent" />
              <span className="text-sm font-medium text-kine-ink">CookieCloud 自动凭据同步</span>
              <Badge className="bg-kine-accent/14 text-kine-accent-text ring-kine-accent/35">
                {settings?.cookiecloud_mode === "external" ? "外部拉取模式" : "内置服务端模式"}
              </Badge>
            </div>
            <p className="text-xs text-kine-secondary">
              在浏览器 CookieCloud 扩展中填入下方服务器地址与 UUID/密码（加密算法选择{" "}
              <code className="rounded-[2px] bg-kine-bg px-1.5 py-0.5 font-tech text-kine-accent-text ring-1 ring-kine-line/12">
                aes-128-cbc-fixed
              </code>
              ），即可自动匹配域名同步 NexusPHP Cookie 并提取 Passkey。
            </p>
            <div className="flex flex-wrap items-center gap-2 pt-0.5">
              <code className="rounded-[2px] border border-kine-line/15 bg-kine-bg px-2.5 py-1 font-tech text-xs text-kine-accent-text">
                {cookieCloudEndpoint}
              </code>
              <button
                type="button"
                onClick={copyEndpoint}
                className="kine-btn-ghost px-2.5 py-1 text-[11px]"
              >
                {copiedEndpoint ? (
                  <Check className="h-3 w-3 text-kine-sage" />
                ) : (
                  <Copy className="h-3 w-3" />
                )}
                {copiedEndpoint ? "已复制" : "复制地址"}
              </button>
              {settings?.cookiecloud_uuid && (
                <span className="font-tech text-[11px] text-kine-muted">
                  UUID: <span className="text-kine-body">{settings.cookiecloud_uuid}</span>
                </span>
              )}
              <Link
                to="/settings"
                search={{ tab: "general" }}
                className="text-[11px] text-kine-accent underline-offset-2 hover:underline"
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
            className="kine-btn-primary shrink-0 px-4 py-2"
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
          className={`flex items-center justify-between gap-3 px-5 py-2.5 text-xs ${
            banner.ok ? "bg-kine-banner-ok text-kine-sage-text" : "bg-kine-banner-err text-kine-crimson-text"
          }`}
        >
          <span>{banner.text}</span>
          <button
            type="button"
            onClick={() => setBanner(null)}
            className="font-tech text-[10px] text-kine-secondary hover:text-kine-ink"
          >
            关闭
          </button>
        </div>
      )}

      {/* Sites Precision Table */}
      <div>
        <div className="flex items-center justify-between border-b border-kine-line/10 bg-kine-surface px-5 py-3">
          <span className="font-tech text-[10px] uppercase tracking-[0.2em] text-kine-secondary">
            站点列表与数据快照
          </span>
          <span className="font-tech text-[11px] text-kine-faint">共 {sites.length} 个站点</span>
        </div>

        {isLoading ? (
          <div className="p-10 text-center font-tech text-xs text-kine-muted">
            LOADING TRACKER NODES...
          </div>
        ) : error ? (
          <div className="p-6 text-xs text-kine-crimson-text">
            加载站点失败：{extractErrorMessage(error)}
          </div>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm">
              <thead className="border-b border-kine-line/10 bg-kine-dock font-tech text-[10px] uppercase tracking-wider text-kine-muted">
                {table.getHeaderGroups().map((hg) => (
                  <tr key={hg.id}>
                    {hg.headers.map((header) => {
                      const canSort = header.column.getCanSort();
                      return (
                        <th key={header.id} className="px-4 py-2.5 font-medium">
                          {canSort ? (
                            <button
                              type="button"
                              onClick={header.column.getToggleSortingHandler()}
                              className="inline-flex items-center gap-1 hover:text-kine-ink"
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
              <tbody className="divide-y divide-kine-line/8">
                {table.getRowModel().rows.length === 0 ? (
                  <tr>
                    <td colSpan={7} className="px-5 py-14 text-center">
                      <p className="font-editorial text-base text-kine-secondary">尚未添加任何 PT 站点</p>
                      <button
                        type="button"
                        onClick={openCreateModal}
                        className="kine-btn-primary mt-4 inline-flex py-2"
                      >
                        <Plus className="h-3.5 w-3.5" /> 添加第一个站点
                      </button>
                    </td>
                  </tr>
                ) : (
                  table.getRowModel().rows.map((row) => (
                    <tr key={row.id} className="hover:bg-kine-surface-2">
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
        subtitle="选择站点模板后自动匹配底层协议与默认域名；所有敏感凭据加密入库"
        footer={
          <>
            <button
              type="button"
              onClick={() => setModalOpen(false)}
              className="kine-btn-ghost px-4 py-2"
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
              className="kine-btn-primary px-4 py-2"
            >
              {saveSiteMutation.isPending ? "保存中..." : editingSite ? "保存修改" : "创建站点"}
            </button>
          </>
        }
      >
        <div className="space-y-4">
          {formError && (
            <div className="rounded border border-kine-crimson/40 bg-kine-crimson/12 px-3.5 py-2 text-xs text-kine-crimson-text">
              {formError}
            </div>
          )}

          {/* Unified Site Template (auto-derives protocol engine) */}
          <div>
            <div className="mb-1.5 flex items-center justify-between gap-2">
              <label className="block text-xs text-kine-secondary">站点模板</label>
              <Badge
                className={
                  isApiTokenEngine(form.engine)
                    ? "bg-kine-accent/14 text-kine-accent-text ring-kine-accent/35 font-tech text-[10px]"
                    : "bg-kine-surface-2 text-kine-secondary ring-kine-line/14 font-tech text-[10px]"
                }
              >
                自动驱动 · {engineBadgeLabel(form.engine)}
              </Badge>
            </div>
            <select
              value={form.template_id}
              onChange={(e) => handleTemplateSelect(e.target.value)}
              className="kine-select w-full py-2 text-sm"
            >
              <option value="">-- 选择内置 / 自定义站点模板 --</option>
              {!hasSelectedTemplateInList && (
                <option value={form.template_id}>{form.template_id}（当前配置）</option>
              )}
              {templates.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name} ({t.id}) · {templateEngineShortLabel(t.engine)} ·{" "}
                  {t.source === "custom" ? "自定义覆盖" : "内置"}
                </option>
              ))}
            </select>
          </div>

          {/* Code, Name, Domain, RSS */}
          <div className="grid gap-3.5 sm:grid-cols-2">
            <div>
              <label className="mb-1.5 block text-xs text-kine-secondary">站点唯一标识（code）</label>
              <input
                type="text"
                placeholder="如 hdsky / mteam"
                value={form.code}
                onChange={(e) => setForm({ ...form, code: e.target.value })}
                className="kine-input font-tech text-xs"
              />
            </div>
            <div>
              <label className="mb-1.5 block text-xs text-kine-secondary">显示名称</label>
              <input
                type="text"
                placeholder="如 HDSky / M-Team"
                value={form.name}
                onChange={(e) => setForm({ ...form, name: e.target.value })}
                className="kine-input"
              />
            </div>
            <div className="sm:col-span-2">
              <label className="mb-1.5 block text-xs text-kine-secondary">站点域名 / API 基址</label>
              <input
                type="text"
                placeholder="https://hdsky.me 或 https://api.m-team.cc"
                value={form.domain}
                onChange={(e) => setForm({ ...form, domain: e.target.value })}
                className="kine-input font-tech text-xs"
              />
            </div>
            <div className="sm:col-span-2">
              <label className="mb-1.5 block text-xs text-kine-secondary">
                {isApiTokenEngine(form.engine)
                  ? `自定义 RSS 订阅地址（可选，留空自动通过 ${form.engine === "piggo" ? "PigGo" : "M-Team"} API 检索最新资源）`
                  : "自定义 RSS 订阅地址（可选，留空按模板与 Passkey 自动拼装）"}
              </label>
              <input
                type="text"
                placeholder="https://example.com/torrentrss.php?rows=50&passkey=..."
                value={form.rss_url}
                onChange={(e) => setForm({ ...form, rss_url: e.target.value })}
                className="kine-input font-tech text-xs"
              />
            </div>
          </div>

          {/* Rate limit, Priority & Toggles */}
          <div className="grid gap-3.5 sm:grid-cols-2">
            <div>
              <label className="mb-1.5 block text-xs text-kine-secondary">单站限速间隔（ms）</label>
              <input
                type="number"
                min={500}
                step={250}
                value={form.rate_limit_ms}
                onChange={(e) => setForm({ ...form, rate_limit_ms: Number(e.target.value) })}
                className="kine-input font-tech text-xs"
              />
            </div>
            <div>
              <label className="mb-1.5 block text-xs text-kine-secondary">站点优先级（选种加分权重）</label>
              <input
                type="number"
                value={form.priority}
                onChange={(e) => setForm({ ...form, priority: Number(e.target.value) })}
                className="kine-input font-tech text-xs"
              />
            </div>
          </div>

          <div className="grid gap-2.5 sm:grid-cols-3">
            <label className="flex cursor-pointer items-center justify-between rounded border border-kine-line/10 bg-kine-bg px-3 py-2.5">
              <span className="text-xs text-kine-body">使用代理访问</span>
              <input
                type="checkbox"
                checked={form.use_proxy}
                onChange={(e) => setForm({ ...form, use_proxy: e.target.checked })}
                className="kine-check"
              />
            </label>
            <label className="flex cursor-pointer items-center justify-between rounded border border-kine-line/10 bg-kine-bg px-3 py-2.5">
              <span className="text-xs text-kine-body">允许 H&amp;R 豁免</span>
              <input
                type="checkbox"
                checked={form.allow_hr}
                onChange={(e) => setForm({ ...form, allow_hr: e.target.checked })}
                className="kine-check"
              />
            </label>
            <label className="flex cursor-pointer items-center justify-between rounded border border-kine-line/10 bg-kine-bg px-3 py-2.5">
              <span className="text-xs text-kine-body">启用该站点</span>
              <input
                type="checkbox"
                checked={form.enabled}
                onChange={(e) => setForm({ ...form, enabled: e.target.checked })}
                className="kine-check"
              />
            </label>
          </div>

          {/* Credentials */}
          <div className="space-y-3 rounded border border-kine-line/10 bg-kine-dock p-4">
            <div className="font-tech text-[10px] uppercase tracking-[0.18em] text-kine-accent">
              站点凭据（AES-256-GCM 静态加密）
            </div>

            {(isApiTokenEngine(form.engine) || editingSite?.has_api_key) && (
              <div>
                <label className="mb-1 flex items-center justify-between text-xs text-kine-secondary">
                  <span>
                    {form.engine === "piggo"
                      ? "存取令牌 / API Key（PigGo 必填，个人中心 → 存取令牌）"
                      : form.engine === "mteam"
                        ? "API Key（M-Team 必填）"
                        : "API Key（可选）"}
                  </span>
                  {editingSite?.has_api_key && (
                    <label className="inline-flex cursor-pointer items-center gap-1.5 text-[11px] text-kine-sage">
                      <Lock className="h-3 w-3" /> 已存储
                      <input
                        type="checkbox"
                        checked={form.clear_api_key}
                        onChange={(e) => setForm({ ...form, clear_api_key: e.target.checked })}
                        className="ml-1 accent-kine-crimson"
                      />
                      <span className="text-kine-crimson-text">清空</span>
                    </label>
                  )}
                </label>
                <input
                  type="password"
                  disabled={form.clear_api_key}
                  placeholder={
                    editingSite?.has_api_key
                      ? "••••••••（留空保持不变）"
                      : form.engine === "piggo"
                        ? "输入 PigGo 32 位存取令牌"
                        : "输入站点 x-api-key"
                  }
                  value={form.api_key}
                  onChange={(e) => setForm({ ...form, api_key: e.target.value })}
                  className="kine-input font-tech text-xs"
                />
              </div>
            )}

            {(!isApiTokenEngine(form.engine) || editingSite?.has_cookie) && (
              <div>
                <label className="mb-1 flex items-center justify-between text-xs text-kine-secondary">
                  <span>Cookie（NexusPHP 站点，亦可由 CookieCloud 自动同步）</span>
                  {editingSite?.has_cookie && (
                    <label className="inline-flex cursor-pointer items-center gap-1.5 text-[11px] text-kine-sage">
                      <Lock className="h-3 w-3" /> 已存储
                      <input
                        type="checkbox"
                        checked={form.clear_cookie}
                        onChange={(e) => setForm({ ...form, clear_cookie: e.target.checked })}
                        className="ml-1 accent-kine-crimson"
                      />
                      <span className="text-kine-crimson-text">清空</span>
                    </label>
                  )}
                </label>
                <textarea
                  rows={2}
                  disabled={form.clear_cookie}
                  placeholder={
                    editingSite?.has_cookie
                      ? "••••••••（留空保持不变）"
                      : "c_secure_uid=...; c_secure_pass=..."
                  }
                  value={form.cookie}
                  onChange={(e) => setForm({ ...form, cookie: e.target.value })}
                  className="kine-input font-tech text-xs"
                />
              </div>
            )}

            {(!isApiTokenEngine(form.engine) || editingSite?.has_passkey) && (
              <div>
                <label className="mb-1 flex items-center justify-between text-xs text-kine-secondary">
                  <span>Passkey（NexusPHP RSS / 下载，CookieCloud 同步时可自动提取）</span>
                  {editingSite?.has_passkey && (
                    <label className="inline-flex cursor-pointer items-center gap-1.5 text-[11px] text-kine-sage">
                      <Lock className="h-3 w-3" /> 已存储
                      <input
                        type="checkbox"
                        checked={form.clear_passkey}
                        onChange={(e) => setForm({ ...form, clear_passkey: e.target.checked })}
                        className="ml-1 accent-kine-crimson"
                      />
                      <span className="text-kine-crimson-text">清空</span>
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
                  className="kine-input font-tech text-xs"
                />
              </div>
            )}
          </div>
        </div>
      </Modal>

      <ConfirmModal
        open={deletingSite !== null}
        onClose={() => setDeletingSite(null)}
        onConfirm={() => {
          if (deletingSite) deleteSiteMutation.mutate(deletingSite.id);
        }}
        title="删除 PT 站点"
        description={
          deletingSite
            ? `确定删除站点「${deletingSite.name} (${deletingSite.code})」？此操作会同时移除其统计快照与本地 RSS 缓存记录。`
            : ""
        }
        confirmLabel="确认删除"
        pendingLabel="删除中..."
        pending={deleteSiteMutation.isPending}
      />
    </div>
  );
}
