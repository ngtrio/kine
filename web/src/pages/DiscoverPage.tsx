import { Fragment, useEffect, useMemo, useState } from "react";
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
  AlertTriangle,
  ArrowLeft,
  ArrowUpDown,
  BookmarkPlus,
  Check,
  ChevronDown,
  ChevronRight,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  Film,
  Flame,
  RefreshCw,
  Rss,
  Search,
  ShieldAlert,
  SlidersHorizontal,
  Sparkles,
  Star,
  Tv,
} from "lucide-react";
import {
  api,
  type MediaType,
  type RssTorrentRow,
  type ScoredTorrent,
  type TmdbSearchResult,
} from "../api/client";
import { Badge } from "../components/Badge";
import {
  extractErrorMessage,
  formatBytes,
  formatDateTime,
  formatEpisodeCode,
  promoMeta,
  tmdbPosterUrl,
} from "../lib/format";

const scoredColumnHelper = createColumnHelper<ScoredTorrent>();
const rssColumnHelper = createColumnHelper<RssTorrentRow>();

type DiscoverTab = "tmdb" | "rss";
type TmdbFilterType = "all" | "movie" | "tv";

function dimensionLabel(dim: string): string {
  const map: Record<string, string> = {
    resolution: "分辨率",
    source: "片源",
    hdr: "HDR",
    audio: "音轨",
    preferred_group: "偏好官组",
    group: "压制组",
    promo: "促销",
    seeders: "做种数",
    site_priority: "站点优先级",
  };
  return map[dim] ?? dim;
}

export function DiscoverPage() {
  const queryClient = useQueryClient();
  const [activeTab, setActiveTab] = useState<DiscoverTab>("tmdb");

  // TMDB Search state
  const [queryInput, setQueryInput] = useState("");
  const [submittedQuery, setSubmittedQuery] = useState("");
  const [mediaFilter, setMediaFilter] = useState<TmdbFilterType>("all");
  const [selectedItem, setSelectedItem] = useState<TmdbSearchResult | null>(null);
  const [selectedSeason, setSelectedSeason] = useState<number | null>(null);

  // Direct manual search fallback (without TMDB selection)
  const [directKeyword, setDirectKeyword] = useState<string | null>(null);

  // Scoring / torrent search controls
  const [profileId, setProfileId] = useState<number | undefined>(undefined);
  const [downloaderId, setDownloaderId] = useState<number | undefined>(undefined);
  const [showRejected, setShowRejected] = useState(false);
  const [expandedRowIds, setExpandedRowIds] = useState<Record<string, boolean>>({});
  const [sorting, setSorting] = useState<SortingState>([{ id: "total_score", desc: true }]);

  // Push / Subscribe feedback
  const [pushedKeys, setPushedKeys] = useState<Record<string, boolean>>({});
  const [pushingKey, setPushingKey] = useState<string | null>(null);
  const [actionBanner, setActionBanner] = useState<{ ok: boolean; text: string } | null>(null);

  // Local RSS tab state
  const [rssInput, setRssInput] = useState("");
  const [rssQuery, setRssQuery] = useState("");

  const { data: profiles = [] } = useQuery({
    queryKey: ["scoring-profiles"],
    queryFn: api.listScoringProfiles,
  });

  const { data: downloaders = [] } = useQuery({
    queryKey: ["downloaders"],
    queryFn: api.listDownloaders,
  });

  useEffect(() => {
    if (profileId === undefined && profiles.length > 0) {
      const def = profiles.find((p) => p.is_default) ?? profiles[0];
      setProfileId(def.id);
    }
  }, [profiles, profileId]);

  useEffect(() => {
    if (downloaderId === undefined && downloaders.length > 0) {
      const def = downloaders.find((d) => d.is_default && d.enabled) ?? downloaders.find((d) => d.enabled);
      if (def) setDownloaderId(def.id);
    }
  }, [downloaders, downloaderId]);

  // TMDB Search query
  const tmdbSearchQuery = useQuery({
    queryKey: ["tmdb-search", submittedQuery, mediaFilter],
    queryFn: () => api.tmdbSearch(submittedQuery, mediaFilter),
    enabled: submittedQuery.trim().length > 0,
  });

  // TMDB Detail query
  const tmdbDetailQuery = useQuery({
    queryKey: ["tmdb-detail", selectedItem?.media_type, selectedItem?.tmdb_id],
    queryFn: () => api.tmdbDetail(selectedItem!.media_type, selectedItem!.tmdb_id),
    enabled: selectedItem != null,
  });

  // Auto-select latest regular season when TV detail loads
  useEffect(() => {
    const detail = tmdbDetailQuery.data;
    if (!detail) return;
    if (detail.media_type === "tv" && detail.seasons.length > 0) {
      const regular = detail.seasons.filter((s) => s.season_number > 0);
      const latest = regular.length > 0 ? regular[regular.length - 1] : detail.seasons[0];
      setSelectedSeason(latest.season_number);
    } else {
      setSelectedSeason(null);
    }
  }, [tmdbDetailQuery.data]);

  // Multi-site Torrent Search mutation (also auto-triggered when detail loads or profile changes)
  const searchTorrentsMutation = useMutation({
    mutationFn: api.searchTorrents,
  });

  const detail = tmdbDetailQuery.data;

  useEffect(() => {
    if (!selectedItem || !detail) return;
    const mt: MediaType = detail.media_type === "tv" ? "tv" : "movie";
    searchTorrentsMutation.mutate({
      keyword: detail.title,
      imdb_id: detail.imdb_id ?? undefined,
      tmdb_id: detail.tmdb_id,
      media_type: mt,
      scoring_profile_id: profileId,
      use_cache: true,
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [detail?.tmdb_id, detail?.imdb_id, profileId]);

  // Trigger direct keyword search when profile changes
  useEffect(() => {
    if (selectedItem || !directKeyword) return;
    searchTorrentsMutation.mutate({
      keyword: directKeyword,
      media_type: mediaFilter === "all" ? undefined : mediaFilter,
      scoring_profile_id: profileId,
      use_cache: true,
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [directKeyword, profileId]);

  const rerunSearch = (useCache: boolean) => {
    setActionBanner(null);
    if (detail) {
      const mt: MediaType = detail.media_type === "tv" ? "tv" : "movie";
      searchTorrentsMutation.mutate({
        keyword: detail.title,
        imdb_id: detail.imdb_id ?? undefined,
        tmdb_id: detail.tmdb_id,
        media_type: mt,
        scoring_profile_id: profileId,
        use_cache: useCache,
      });
    } else if (directKeyword) {
      searchTorrentsMutation.mutate({
        keyword: directKeyword,
        media_type: mediaFilter === "all" ? undefined : mediaFilter,
        scoring_profile_id: profileId,
        use_cache: useCache,
      });
    }
  };

  // Push download mutation
  const pushMutation = useMutation({
    mutationFn: async (params: {
      key: string;
      site_id: number;
      site_torrent_id: string;
      download_url: string;
      title: string;
      tmdb_id?: number | null;
      media_type?: MediaType | string | null;
      size_bytes?: number;
      info_hash?: string | null;
    }) => {
      setPushingKey(params.key);
      const task = await api.pushDownload({
        site_id: params.site_id,
        site_torrent_id: params.site_torrent_id,
        download_url: params.download_url,
        title: params.title,
        tmdb_id: params.tmdb_id ?? null,
        media_type: params.media_type ?? null,
        downloader_id: downloaderId ?? null,
        size_bytes: params.size_bytes,
        info_hash: params.info_hash ?? null,
      });
      return { key: params.key, task };
    },
    onSuccess: async ({ key, task }) => {
      setPushedKeys((prev) => ({ ...prev, [key]: true }));
      setActionBanner({
        ok: true,
        text: `已推送至 Transmission：「${task.title}」（状态：${task.status}）`,
      });
      await queryClient.invalidateQueries({ queryKey: ["downloads"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => {
      setActionBanner({ ok: false, text: extractErrorMessage(err, "推送下载失败") });
    },
    onSettled: () => setPushingKey(null),
  });

  // Subscribe mutation
  const subscribeMutation = useMutation({
    mutationFn: () => {
      if (!selectedItem) throw new Error("未选择影片");
      const src = detail ?? selectedItem;
      const mt: MediaType = src.media_type === "tv" ? "tv" : "movie";
      return api.createSubscription({
        tmdb_id: src.tmdb_id,
        media_type: mt,
        season_number: mt === "tv" ? selectedSeason : null,
        scoring_profile_id: profileId ?? null,
        title: src.title,
        original_title: src.original_title,
        year: src.year,
        poster_path: src.poster_path,
        imdb_id: detail?.imdb_id ?? null,
      });
    },
    onSuccess: async (sub) => {
      setActionBanner({
        ok: true,
        text: `已添加订阅：「${sub.title}」${sub.season_number != null ? `（第 ${sub.season_number} 季）` : ""}`,
      });
      await queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => {
      setActionBanner({ ok: false, text: extractErrorMessage(err, "添加订阅失败") });
    },
  });

  // Local RSS query
  const rssSearchQuery = useQuery({
    queryKey: ["rss-search", rssQuery],
    queryFn: () => api.searchRss(rssQuery, 50),
    enabled: activeTab === "rss",
  });

  const rawScoredResults = searchTorrentsMutation.data?.results ?? [];
  const siteErrors = searchTorrentsMutation.data?.site_errors ?? [];

  const passedCount = useMemo(
    () => rawScoredResults.filter((r) => r.passed).length,
    [rawScoredResults],
  );
  const rejectedCount = rawScoredResults.length - passedCount;

  const visibleResults = useMemo(() => {
    if (showRejected) return rawScoredResults;
    return rawScoredResults.filter((r) => r.passed);
  }, [rawScoredResults, showRejected]);

  const toggleExpand = (key: string) => {
    setExpandedRowIds((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  const scoredColumns = useMemo(
    () => [
      scoredColumnHelper.accessor("total_score", {
        id: "total_score",
        header: "评分明细",
        cell: (info) => {
          const row = info.row.original;
          const rowKey = `${row.item.site_id}:${row.item.site_torrent_id}`;
          const expanded = !!expandedRowIds[rowKey];
          return (
            <div className="group relative min-w-[92px]">
              <button
                type="button"
                onClick={() => toggleExpand(rowKey)}
                className={`inline-flex items-center gap-1 rounded-lg px-2.5 py-1 font-mono text-xs font-semibold ring-1 transition ${
                  row.passed
                    ? "bg-indigo-500/15 text-indigo-200 ring-indigo-500/35 hover:bg-indigo-500/25"
                    : "bg-rose-500/10 text-rose-300 line-through ring-rose-500/30 hover:bg-rose-500/20"
                }`}
              >
                {expanded ? (
                  <ChevronDown className="h-3 w-3" />
                ) : (
                  <ChevronRight className="h-3 w-3" />
                )}
                {row.total_score.toFixed(1)}
              </button>

              {/* Hover quick breakdown popover */}
              <div className="pointer-events-none invisible absolute left-0 top-full z-30 mt-1.5 w-64 rounded-xl border border-slate-700 bg-slate-900/98 p-3 text-xs shadow-2xl opacity-0 transition group-hover:visible group-hover:opacity-100">
                <div className="mb-1.5 flex items-center justify-between border-b border-slate-800 pb-1 font-medium text-slate-200">
                  <span>ScoreBreakdown</span>
                  <span className="font-mono text-indigo-300">
                    {row.total_score.toFixed(1)} 分
                  </span>
                </div>
                {!row.passed && row.reject_reasons.length > 0 && (
                  <div className="mb-2 space-y-1 rounded-md bg-rose-500/10 p-2 text-[11px] text-rose-300">
                    <div className="font-medium">硬过滤淘汰原因：</div>
                    {row.reject_reasons.map((r, idx) => (
                      <div key={idx}>• {r}</div>
                    ))}
                  </div>
                )}
                {row.breakdown.length === 0 ? (
                  <div className="text-[11px] text-slate-500">无得分项</div>
                ) : (
                  <div className="space-y-1">
                    {row.breakdown.map((f, idx) => (
                      <div key={idx} className="flex items-center justify-between gap-2 text-[11px]">
                        <span className="truncate text-slate-300">
                          <span className="text-slate-500">{dimensionLabel(f.dimension)} · </span>
                          {f.label}
                        </span>
                        <span
                          className={`shrink-0 font-mono ${
                            f.points >= 0 ? "text-emerald-400" : "text-rose-400"
                          }`}
                        >
                          {f.points >= 0 ? `+${f.points.toFixed(1)}` : f.points.toFixed(1)}
                        </span>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            </div>
          );
        },
      }),
      scoredColumnHelper.accessor((r) => r.item.title, {
        id: "title",
        header: "种子标题 / 副标题",
        enableSorting: false,
        cell: (info) => {
          const { item, parsed, passed, reject_reasons } = info.row.original;
          return (
            <div className="max-w-md space-y-1">
              <div className="flex items-start gap-1.5">
                <span
                  className={`break-all text-xs font-medium leading-snug ${
                    passed ? "text-slate-100" : "text-slate-400"
                  }`}
                >
                  {item.title}
                </span>
                {item.details_url && (
                  <a
                    href={item.details_url}
                    target="_blank"
                    rel="noreferrer"
                    title="打开原站种子详情"
                    className="mt-0.5 shrink-0 text-slate-500 hover:text-indigo-400"
                  >
                    <ExternalLink className="h-3.5 w-3.5" />
                  </a>
                )}
              </div>
              {item.subtitle && (
                <div className="text-[11px] leading-snug text-slate-400">{item.subtitle}</div>
              )}
              <div className="flex flex-wrap items-center gap-1 pt-0.5">
                {parsed.has_chinese_sub && (
                  <Badge className="bg-amber-500/15 text-amber-300 ring-amber-500/30">中字</Badge>
                )}
                {parsed.season != null && (
                  <Badge className="bg-slate-800 font-mono text-slate-300 ring-slate-700">
                    {parsed.episodes.length > 0
                      ? `S${String(parsed.season).padStart(2, "0")}E${String(parsed.episodes[0]).padStart(2, "0")}${
                          parsed.episodes.length > 1
                            ? `-E${String(parsed.episodes[parsed.episodes.length - 1]).padStart(2, "0")}`
                            : ""
                        }`
                      : `S${String(parsed.season).padStart(2, "0")} 全季`}
                  </Badge>
                )}
                {!passed && reject_reasons.length > 0 && (
                  <Badge className="bg-rose-500/15 text-rose-300 ring-rose-500/30">
                    淘汰: {reject_reasons[0]}
                  </Badge>
                )}
              </div>
            </div>
          );
        },
      }),
      scoredColumnHelper.accessor((r) => r.item.site_code, {
        id: "site",
        header: "站点",
        cell: (info) => (
          <Badge className="bg-slate-800 font-mono text-slate-200 ring-slate-700">
            {info.getValue()}
          </Badge>
        ),
      }),
      scoredColumnHelper.display({
        id: "specs",
        header: "规格 / 官组",
        cell: (info) => {
          const { parsed } = info.row.original;
          return (
            <div className="flex min-w-[140px] flex-wrap gap-1">
              {parsed.resolution && (
                <Badge className="bg-indigo-500/15 text-indigo-300 ring-indigo-500/30">
                  {parsed.resolution}
                </Badge>
              )}
              {parsed.source && (
                <Badge className="bg-sky-500/15 text-sky-300 ring-sky-500/30">
                  {parsed.source}
                </Badge>
              )}
              {parsed.hdr && (
                <Badge className="bg-fuchsia-500/15 text-fuchsia-300 ring-fuchsia-500/30">
                  {parsed.hdr}
                </Badge>
              )}
              {parsed.audio && (
                <Badge className="bg-slate-800 text-slate-300 ring-slate-700">
                  {parsed.audio}
                </Badge>
              )}
              {parsed.release_group && (
                <Badge className="bg-emerald-500/15 text-emerald-300 ring-emerald-500/30">
                  {parsed.release_group}
                </Badge>
              )}
              {!parsed.resolution && !parsed.source && !parsed.release_group && (
                <span className="text-xs text-slate-500">—</span>
              )}
            </div>
          );
        },
      }),
      scoredColumnHelper.display({
        id: "promo_hr",
        header: "促销 / HR",
        cell: (info) => {
          const { item } = info.row.original;
          const pm = promoMeta(item.promo);
          return (
            <div className="flex min-w-[85px] flex-wrap gap-1">
              {pm && <Badge className={pm.className}>{pm.label}</Badge>}
              {item.has_hr && (
                <Badge className="bg-rose-500/15 text-rose-300 ring-rose-500/35">
                  <ShieldAlert className="h-3 w-3" /> H&amp;R
                </Badge>
              )}
              {!pm && !item.has_hr && <span className="text-xs text-slate-500">常规</span>}
            </div>
          );
        },
      }),
      scoredColumnHelper.accessor((r) => r.item.size_bytes, {
        id: "size_bytes",
        header: "体积",
        cell: (info) => (
          <span className="whitespace-nowrap font-mono text-xs text-slate-200">
            {formatBytes(info.getValue())}
          </span>
        ),
      }),
      scoredColumnHelper.accessor((r) => r.item.seeders, {
        id: "seeders",
        header: "做种",
        cell: (info) => {
          const { item } = info.row.original;
          return (
            <div className="whitespace-nowrap font-mono text-xs">
              <span className={item.seeders > 0 ? "text-emerald-300" : "text-rose-400"}>
                {item.seeders}
              </span>
              <span className="text-slate-600"> / {item.leechers}</span>
            </div>
          );
        },
      }),
      scoredColumnHelper.display({
        id: "actions",
        header: "操作",
        cell: (info) => {
          const { item } = info.row.original;
          const key = `${item.site_id}:${item.site_torrent_id}`;
          const isPushing = pushingKey === key;
          const isPushed = !!pushedKeys[key];
          return (
            <button
              type="button"
              disabled={isPushing || isPushed}
              onClick={() => {
                setActionBanner(null);
                pushMutation.mutate({
                  key,
                  site_id: item.site_id,
                  site_torrent_id: item.site_torrent_id,
                  download_url: item.download_url,
                  title: item.title,
                  tmdb_id: detail?.tmdb_id ?? selectedItem?.tmdb_id ?? null,
                  media_type: detail?.media_type ?? selectedItem?.media_type ?? null,
                  size_bytes: item.size_bytes,
                  info_hash: item.info_hash,
                });
              }}
              className={`inline-flex items-center gap-1 whitespace-nowrap rounded-lg px-3 py-1.5 text-xs font-medium transition ${
                isPushed
                  ? "bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-500/30"
                  : "bg-indigo-600 text-white hover:bg-indigo-500 disabled:opacity-50"
              }`}
            >
              {isPushed ? (
                <>
                  <Check className="h-3.5 w-3.5" /> 已推送
                </>
              ) : (
                <>
                  <Download className="h-3.5 w-3.5" />
                  {isPushing ? "推送中..." : "推送下载"}
                </>
              )}
            </button>
          );
        },
      }),
    ],
    [expandedRowIds, pushingKey, pushedKeys, pushMutation, detail, selectedItem],
  );

  const scoredTable = useReactTable({
    data: visibleResults,
    columns: scoredColumns,
    state: { sorting },
    onSortingChange: setSorting,
    getCoreRowModel: getCoreRowModel(),
    getSortedRowModel: getSortedRowModel(),
  });

  const rssColumns = useMemo(
    () => [
      rssColumnHelper.accessor("title", {
        header: "标题 / 副标题",
        cell: (info) => {
          const row = info.row.original;
          return (
            <div className="max-w-lg space-y-1">
              <div className="flex items-start gap-1.5">
                <span className="break-all text-xs font-medium text-slate-100">{row.title}</span>
                {row.details_url && (
                  <a
                    href={row.details_url}
                    target="_blank"
                    rel="noreferrer"
                    className="mt-0.5 shrink-0 text-slate-500 hover:text-indigo-400"
                  >
                    <ExternalLink className="h-3.5 w-3.5" />
                  </a>
                )}
              </div>
              {row.subtitle && <div className="text-[11px] text-slate-400">{row.subtitle}</div>}
              <div className="flex flex-wrap gap-1">
                {row.imdb_id && (
                  <Badge className="bg-amber-500/10 font-mono text-amber-300 ring-amber-500/25">
                    {row.imdb_id}
                  </Badge>
                )}
                {row.parsed?.resolution && (
                  <Badge className="bg-indigo-500/15 text-indigo-300 ring-indigo-500/30">
                    {row.parsed.resolution}
                  </Badge>
                )}
                {row.parsed?.release_group && (
                  <Badge className="bg-emerald-500/15 text-emerald-300 ring-emerald-500/30">
                    {row.parsed.release_group}
                  </Badge>
                )}
                {row.parsed?.has_chinese_sub && (
                  <Badge className="bg-amber-500/15 text-amber-300 ring-amber-500/30">中字</Badge>
                )}
                {row.parsed?.season != null && (
                  <Badge className="bg-slate-800 font-mono text-slate-300 ring-slate-700">
                    {formatEpisodeCode(row.parsed.season, row.parsed.episodes[0] ?? null)}
                  </Badge>
                )}
              </div>
            </div>
          );
        },
      }),
      rssColumnHelper.accessor("site_code", {
        header: "站点",
        cell: (info) => (
          <Badge className="bg-slate-800 font-mono text-slate-200 ring-slate-700">
            {info.getValue()}
          </Badge>
        ),
      }),
      rssColumnHelper.display({
        id: "rss_promo",
        header: "促销 / HR",
        cell: (info) => {
          const row = info.row.original;
          const pm = promoMeta(row.promo);
          return (
            <div className="flex flex-wrap gap-1">
              {pm && <Badge className={pm.className}>{pm.label}</Badge>}
              {row.has_hr && (
                <Badge className="bg-rose-500/15 text-rose-300 ring-rose-500/35">H&amp;R</Badge>
              )}
              {!pm && !row.has_hr && <span className="text-xs text-slate-500">常规</span>}
            </div>
          );
        },
      }),
      rssColumnHelper.accessor("size_bytes", {
        header: "体积",
        cell: (info) => (
          <span className="whitespace-nowrap font-mono text-xs text-slate-200">
            {formatBytes(info.getValue())}
          </span>
        ),
      }),
      rssColumnHelper.accessor("seeders", {
        header: "做种",
        cell: (info) => (
          <span className="font-mono text-xs text-emerald-300">{info.getValue()}</span>
        ),
      }),
      rssColumnHelper.accessor("fetched_at", {
        header: "抓取时间",
        cell: (info) => (
          <span className="whitespace-nowrap font-mono text-[11px] text-slate-400">
            {formatDateTime(info.row.original.published_at ?? info.getValue()).slice(5, 16)}
          </span>
        ),
      }),
      rssColumnHelper.display({
        id: "rss_push",
        header: "操作",
        cell: (info) => {
          const row = info.row.original;
          const key = `rss:${row.site_id}:${row.site_torrent_id}`;
          const isPushing = pushingKey === key;
          const isPushed = !!pushedKeys[key];
          return (
            <button
              type="button"
              disabled={isPushing || isPushed}
              onClick={() => {
                setActionBanner(null);
                pushMutation.mutate({
                  key,
                  site_id: row.site_id,
                  site_torrent_id: row.site_torrent_id,
                  download_url: row.download_url,
                  title: row.title,
                  tmdb_id: row.tmdb_id,
                  media_type: row.media_type,
                  size_bytes: row.size_bytes,
                  info_hash: row.info_hash,
                });
              }}
              className={`inline-flex items-center gap-1 whitespace-nowrap rounded-lg px-2.5 py-1.5 text-xs font-medium transition ${
                isPushed
                  ? "bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-500/30"
                  : "bg-indigo-600 text-white hover:bg-indigo-500 disabled:opacity-50"
              }`}
            >
              {isPushed ? (
                <>
                  <Check className="h-3.5 w-3.5" /> 已推送
                </>
              ) : (
                <>
                  <Download className="h-3.5 w-3.5" /> 推送
                </>
              )}
            </button>
          );
        },
      }),
    ],
    [pushingKey, pushedKeys, pushMutation],
  );

  const rssTable = useReactTable({
    data: rssSearchQuery.data ?? [],
    columns: rssColumns,
    getCoreRowModel: getCoreRowModel(),
  });

  const showingScoredView = selectedItem != null || directKeyword != null;

  return (
    <div className="space-y-6">
      {/* Page Header & Tab Switcher */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-semibold text-white">发现与多站聚合选种</h2>
          <p className="text-xs text-slate-400">
            TMDB 元数据检索 · 双层检索（RSS 本地缓存 + 限速 IMDb 实查）· 硬过滤与加权打分明细
          </p>
        </div>
        <div className="inline-flex rounded-xl border border-slate-800 bg-slate-900 p-1">
          <button
            type="button"
            onClick={() => setActiveTab("tmdb")}
            className={`inline-flex items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-xs font-medium transition ${
              activeTab === "tmdb"
                ? "bg-indigo-600 text-white"
                : "text-slate-400 hover:text-slate-200"
            }`}
          >
            <Sparkles className="h-3.5 w-3.5" />
            TMDB 选种搜索
          </button>
          <button
            type="button"
            onClick={() => setActiveTab("rss")}
            className={`inline-flex items-center gap-1.5 rounded-lg px-3.5 py-1.5 text-xs font-medium transition ${
              activeTab === "rss"
                ? "bg-indigo-600 text-white"
                : "text-slate-400 hover:text-slate-200"
            }`}
          >
            <Rss className="h-3.5 w-3.5" />
            本地 RSS 缓存快搜
          </button>
        </div>
      </div>

      {actionBanner && (
        <div
          className={`flex items-center justify-between rounded-lg border px-4 py-2.5 text-xs ${
            actionBanner.ok
              ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300"
              : "border-rose-500/30 bg-rose-500/10 text-rose-300"
          }`}
        >
          <span>{actionBanner.text}</span>
          <button
            type="button"
            onClick={() => setActionBanner(null)}
            className="text-slate-400 hover:text-white"
          >
            关闭
          </button>
        </div>
      )}

      {/* TAB 1: TMDB DISCOVER & MULTI-SITE SCORED SEARCH */}
      {activeTab === "tmdb" && (
        <div className="space-y-5">
          {/* Search Bar */}
          <form
            className="flex flex-wrap items-center gap-2.5 rounded-xl border border-slate-800 bg-slate-900/70 p-3.5"
            onSubmit={(e) => {
              e.preventDefault();
              const q = queryInput.trim();
              if (!q) return;
              setSelectedItem(null);
              setDirectKeyword(null);
              setSubmittedQuery(q);
            }}
          >
            <div className="relative min-w-[240px] flex-1">
              <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-slate-500" />
              <input
                type="text"
                value={queryInput}
                onChange={(e) => setQueryInput(e.target.value)}
                placeholder="输入影片中文名、原名或年份，例如：沙丘、Dune、繁花..."
                className="w-full rounded-lg border border-slate-700 bg-slate-950 py-2 pl-9 pr-3 text-sm text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
              />
            </div>

            <div className="inline-flex rounded-lg border border-slate-700 bg-slate-950 p-0.5 text-xs">
              {(
                [
                  { id: "all", label: "全部" },
                  { id: "movie", label: "电影" },
                  { id: "tv", label: "剧集" },
                ] as const
              ).map((opt) => (
                <button
                  key={opt.id}
                  type="button"
                  onClick={() => setMediaFilter(opt.id)}
                  className={`rounded-md px-3 py-1.5 font-medium transition ${
                    mediaFilter === opt.id
                      ? "bg-indigo-600 text-white"
                      : "text-slate-400 hover:text-slate-200"
                  }`}
                >
                  {opt.label}
                </button>
              ))}
            </div>

            <button
              type="submit"
              className="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white transition hover:bg-indigo-500"
            >
              <Search className="h-3.5 w-3.5" />
              搜 TMDB
            </button>

            <button
              type="button"
              disabled={!queryInput.trim()}
              onClick={() => {
                const q = queryInput.trim();
                if (!q) return;
                setSelectedItem(null);
                setDirectKeyword(q);
              }}
              title="跳过 TMDB 直接按关键字聚合搜索已启用 PT 站点"
              className="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-xs font-medium text-slate-200 transition hover:border-indigo-500 hover:text-indigo-300 disabled:opacity-40"
            >
              <Flame className="h-3.5 w-3.5" />
              直搜 PT 站
            </button>
          </form>

          {/* Detail + Scored Results Workspace */}
          {showingScoredView ? (
            <div className="space-y-5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <button
                  type="button"
                  onClick={() => {
                    setSelectedItem(null);
                    setDirectKeyword(null);
                    setExpandedRowIds({});
                  }}
                  className="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 bg-slate-900 px-3 py-1.5 text-xs text-slate-300 transition hover:border-indigo-500 hover:text-white"
                >
                  <ArrowLeft className="h-3.5 w-3.5" />
                  返回影片列表
                </button>

                <div className="flex flex-wrap items-center gap-2">
                  <div className="inline-flex items-center gap-1.5 text-xs text-slate-400">
                    <SlidersHorizontal className="h-3.5 w-3.5" />
                    <span>打分档位：</span>
                    <select
                      value={profileId ?? ""}
                      onChange={(e) =>
                        setProfileId(e.target.value ? Number(e.target.value) : undefined)
                      }
                      className="rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-200 focus:border-indigo-500 focus:outline-none"
                    >
                      {profiles.map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.name}
                          {p.is_default ? "（默认）" : ""}
                        </option>
                      ))}
                    </select>
                  </div>

                  {downloaders.filter((d) => d.enabled).length > 1 && (
                    <select
                      value={downloaderId ?? ""}
                      onChange={(e) =>
                        setDownloaderId(e.target.value ? Number(e.target.value) : undefined)
                      }
                      title="推送目标 Transmission 实例"
                      className="rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-200 focus:border-indigo-500 focus:outline-none"
                    >
                      {downloaders
                        .filter((d) => d.enabled)
                        .map((d) => (
                          <option key={d.id} value={d.id}>
                            下载器：{d.name}
                          </option>
                        ))}
                    </select>
                  )}

                  <button
                    type="button"
                    disabled={searchTorrentsMutation.isPending}
                    onClick={() => rerunSearch(false)}
                    className="inline-flex items-center gap-1.5 rounded-lg border border-slate-700 bg-slate-900 px-3 py-1.5 text-xs text-slate-200 transition hover:border-indigo-500 hover:text-indigo-300 disabled:opacity-50"
                  >
                    <RefreshCw
                      className={`h-3.5 w-3.5 ${searchTorrentsMutation.isPending ? "animate-spin" : ""}`}
                    />
                    实时重搜
                  </button>
                </div>
              </div>

              {/* TMDB Detail Header Card */}
              {selectedItem && (
                <div className="rounded-xl border border-slate-800 bg-slate-900/80 p-4">
                  <div className="flex flex-col gap-4 sm:flex-row">
                    <div className="h-36 w-24 shrink-0 overflow-hidden rounded-lg border border-slate-800 bg-slate-950">
                      {tmdbPosterUrl(detail?.poster_path ?? selectedItem.poster_path, "w185") ? (
                        <img
                          src={
                            tmdbPosterUrl(detail?.poster_path ?? selectedItem.poster_path, "w185")!
                          }
                          alt={selectedItem.title}
                          className="h-full w-full object-cover"
                        />
                      ) : (
                        <div className="flex h-full w-full items-center justify-center text-slate-600">
                          <Film className="h-7 w-7" />
                        </div>
                      )}
                    </div>

                    <div className="min-w-0 flex-1 space-y-2.5">
                      <div className="flex flex-wrap items-start justify-between gap-3">
                        <div>
                          <div className="flex flex-wrap items-center gap-2">
                            <h3 className="text-lg font-semibold text-white">
                              {detail?.title ?? selectedItem.title}
                            </h3>
                            {(detail?.year ?? selectedItem.year) && (
                              <span className="font-mono text-xs text-slate-400">
                                ({detail?.year ?? selectedItem.year})
                              </span>
                            )}
                            <Badge className="bg-indigo-500/15 text-indigo-300 ring-indigo-500/30">
                              {(detail?.media_type ?? selectedItem.media_type) === "tv"
                                ? "剧集"
                                : "电影"}
                            </Badge>
                            {detail?.imdb_id && (
                              <Badge className="bg-amber-500/15 font-mono text-amber-300 ring-amber-500/30">
                                {detail.imdb_id}
                              </Badge>
                            )}
                          </div>
                          {(detail?.original_title ?? selectedItem.original_title) && (
                            <div className="mt-0.5 text-xs text-slate-400">
                              {detail?.original_title ?? selectedItem.original_title} · TMDB #
                              {selectedItem.tmdb_id}
                            </div>
                          )}
                        </div>

                        <div className="flex flex-wrap items-center gap-2">
                          {detail?.media_type === "tv" && detail.seasons.length > 0 && (
                            <select
                              value={selectedSeason ?? ""}
                              onChange={(e) =>
                                setSelectedSeason(e.target.value ? Number(e.target.value) : null)
                              }
                              className="rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-200 focus:border-indigo-500 focus:outline-none"
                            >
                              <option value="">整剧（全季）</option>
                              {detail.seasons.map((s) => (
                                <option key={s.season_number} value={s.season_number}>
                                  {s.name}（S{String(s.season_number).padStart(2, "0")} ·{" "}
                                  {s.episode_count} 集）
                                </option>
                              ))}
                            </select>
                          )}

                          <button
                            type="button"
                            disabled={subscribeMutation.isPending}
                            onClick={() => {
                              setActionBanner(null);
                              subscribeMutation.mutate();
                            }}
                            className="inline-flex items-center gap-1.5 rounded-lg bg-emerald-600 px-3.5 py-1.5 text-xs font-medium text-white transition hover:bg-emerald-500 disabled:opacity-50"
                          >
                            <BookmarkPlus className="h-3.5 w-3.5" />
                            {subscribeMutation.isPending ? "订阅中..." : "添加订阅"}
                          </button>
                        </div>
                      </div>

                      {tmdbDetailQuery.isLoading ? (
                        <div className="text-xs text-slate-500">正在加载 TMDB 详情与 IMDb ID...</div>
                      ) : tmdbDetailQuery.error ? (
                        <div className="text-xs text-rose-300">
                          获取详情失败：{extractErrorMessage(tmdbDetailQuery.error)}
                        </div>
                      ) : (
                        <p className="line-clamp-3 text-xs leading-relaxed text-slate-300">
                          {detail?.overview || selectedItem.overview || "暂无简介"}
                        </p>
                      )}
                    </div>
                  </div>
                </div>
              )}

              {directKeyword && !selectedItem && (
                <div className="flex items-center justify-between rounded-xl border border-slate-800 bg-slate-900/70 px-4 py-3 text-xs text-slate-300">
                  <span>
                    直搜关键字：<span className="font-semibold text-white">{directKeyword}</span>
                  </span>
                </div>
              )}

              {/* Site Errors */}
              {siteErrors.length > 0 && (
                <div className="rounded-xl border border-amber-500/30 bg-amber-500/10 p-3 text-xs text-amber-200">
                  <div className="flex items-center gap-1.5 font-medium">
                    <AlertTriangle className="h-4 w-4 shrink-0" />
                    部分站点查询异常（其余正常站点结果已展示）：
                  </div>
                  <div className="mt-1 flex flex-wrap gap-x-4 gap-y-1 font-mono text-[11px] text-amber-300/90">
                    {siteErrors.map((se, i) => (
                      <span key={i}>
                        [{se.site_code}] {se.error}
                      </span>
                    ))}
                  </div>
                </div>
              )}

              {/* Scored Results TanStack Table */}
              <div className="rounded-xl border border-slate-800 bg-slate-900/70">
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-slate-800 px-5 py-3.5">
                  <div className="flex items-center gap-3">
                    <h3 className="text-sm font-medium text-white">多站聚合选种结果</h3>
                    <span className="text-xs text-slate-400">
                      通过硬过滤 <strong className="text-emerald-300">{passedCount}</strong> 条
                      {rejectedCount > 0 && (
                        <>
                          {" "}
                          · 已淘汰 <strong className="text-rose-300">{rejectedCount}</strong> 条
                        </>
                      )}
                    </span>
                  </div>
                  <button
                    type="button"
                    onClick={() => setShowRejected((v) => !v)}
                    className={`inline-flex items-center gap-1.5 rounded-lg border px-2.5 py-1 text-xs transition ${
                      showRejected
                        ? "border-rose-500/40 bg-rose-500/10 text-rose-300"
                        : "border-slate-700 bg-slate-950/60 text-slate-400 hover:text-slate-200"
                    }`}
                  >
                    {showRejected ? <Eye className="h-3.5 w-3.5" /> : <EyeOff className="h-3.5 w-3.5" />}
                    {showRejected ? "隐藏已淘汰" : `显示已淘汰 (${rejectedCount})`}
                  </button>
                </div>

                {searchTorrentsMutation.isPending ? (
                  <div className="p-10 text-center text-sm text-slate-400">
                    正在跨站限速查询并执行硬过滤与加权打分...
                  </div>
                ) : searchTorrentsMutation.error ? (
                  <div className="p-6 text-sm text-rose-300">
                    聚合搜种失败：{extractErrorMessage(searchTorrentsMutation.error)}
                  </div>
                ) : (
                  <div className="overflow-x-auto">
                    <table className="w-full text-left text-sm">
                      <thead className="border-b border-slate-800 bg-slate-950/40 text-xs text-slate-400">
                        {scoredTable.getHeaderGroups().map((hg) => (
                          <tr key={hg.id}>
                            {hg.headers.map((header) => (
                              <th key={header.id} className="px-4 py-3 font-medium">
                                {header.column.getCanSort() ? (
                                  <button
                                    type="button"
                                    onClick={header.column.getToggleSortingHandler()}
                                    className="inline-flex items-center gap-1 hover:text-slate-200"
                                  >
                                    {flexRender(
                                      header.column.columnDef.header,
                                      header.getContext(),
                                    )}
                                    <ArrowUpDown className="h-3 w-3 opacity-60" />
                                  </button>
                                ) : (
                                  flexRender(header.column.columnDef.header, header.getContext())
                                )}
                              </th>
                            ))}
                          </tr>
                        ))}
                      </thead>
                      <tbody className="divide-y divide-slate-800/70">
                        {scoredTable.getRowModel().rows.length === 0 ? (
                          <tr>
                            <td colSpan={8} className="px-5 py-10 text-center text-xs text-slate-500">
                              {rawScoredResults.length > 0
                                ? `全部 ${rawScoredResults.length} 条种子被当前硬过滤规则淘汰，可点击右上角「显示已淘汰」查看原因`
                                : "暂未在已启用站点中找到匹配种子，请确认已配置并启用 PT 站点"}
                            </td>
                          </tr>
                        ) : (
                          scoredTable.getRowModel().rows.map((row) => {
                            const orig = row.original;
                            const rowKey = `${orig.item.site_id}:${orig.item.site_torrent_id}`;
                            const isExpanded = !!expandedRowIds[rowKey];
                            return (
                              <Fragment key={row.id}>
                                <tr
                                  className={`transition hover:bg-slate-800/30 ${
                                    !orig.passed ? "bg-rose-950/10 opacity-75" : ""
                                  }`}
                                >
                                  {row.getVisibleCells().map((cell) => (
                                    <td key={cell.id} className="px-4 py-3 align-top">
                                      {flexRender(cell.column.columnDef.cell, cell.getContext())}
                                    </td>
                                  ))}
                                </tr>
                                {isExpanded && (
                                  <tr className="bg-slate-950/60">
                                    <td colSpan={8} className="px-5 py-3">
                                      <div className="space-y-2 text-xs">
                                        {orig.reject_reasons.length > 0 && (
                                          <div className="flex flex-wrap items-center gap-2 text-rose-300">
                                            <span className="font-medium">淘汰原因：</span>
                                            {orig.reject_reasons.map((r, i) => (
                                              <Badge
                                                key={i}
                                                className="bg-rose-500/15 text-rose-300 ring-rose-500/30"
                                              >
                                                {r}
                                              </Badge>
                                            ))}
                                          </div>
                                        )}
                                        <div className="flex flex-wrap items-center gap-2">
                                          <span className="font-medium text-slate-400">
                                            加权打分明细：
                                          </span>
                                          {orig.breakdown.length === 0 ? (
                                            <span className="text-slate-500">无加分项</span>
                                          ) : (
                                            orig.breakdown.map((f, i) => (
                                              <span
                                                key={i}
                                                className="inline-flex items-center gap-1.5 rounded-md border border-slate-800 bg-slate-900 px-2.5 py-1 text-[11px]"
                                              >
                                                <span className="text-slate-500">
                                                  {dimensionLabel(f.dimension)}
                                                </span>
                                                <span className="text-slate-200">{f.label}</span>
                                                <span
                                                  className={`font-mono font-semibold ${
                                                    f.points >= 0
                                                      ? "text-emerald-400"
                                                      : "text-rose-400"
                                                  }`}
                                                >
                                                  {f.points >= 0
                                                    ? `+${f.points.toFixed(1)}`
                                                    : f.points.toFixed(1)}
                                                </span>
                                              </span>
                                            ))
                                          )}
                                        </div>
                                      </div>
                                    </td>
                                  </tr>
                                )}
                              </Fragment>
                            );
                          })
                        )}
                      </tbody>
                    </table>
                  </div>
                )}
              </div>
            </div>
          ) : (
            /* TMDB Poster Grid */
            <div>
              {tmdbSearchQuery.isFetching ? (
                <div className="rounded-xl border border-slate-800 bg-slate-900/60 p-10 text-center text-sm text-slate-400">
                  正在检索 TMDB 影视库...
                </div>
              ) : tmdbSearchQuery.error ? (
                <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 p-4 text-sm text-rose-300">
                  TMDB 搜索失败：{extractErrorMessage(tmdbSearchQuery.error)}
                  （请确认已在系统设置中填写 TMDB API Key，或使用「直搜 PT 站」）
                </div>
              ) : !submittedQuery ? (
                <div className="rounded-xl border border-slate-800 bg-slate-900/60 p-12 text-center">
                  <Film className="mx-auto h-9 w-9 text-indigo-400/70" />
                  <p className="mt-3 text-sm font-medium text-slate-200">
                    搜索电影或剧集，开启跨站智能选种
                  </p>
                  <p className="mt-1 text-xs text-slate-500">
                    点击任意 TMDB 海报卡片，系统将自动提取 IMDb ID 并发检索已启用 PT 站点，呈现完整评分明细
                  </p>
                </div>
              ) : (tmdbSearchQuery.data?.length ?? 0) === 0 ? (
                <div className="rounded-xl border border-slate-800 bg-slate-900/60 p-10 text-center text-sm text-slate-400">
                  未在 TMDB 中找到与「{submittedQuery}」匹配的影片
                </div>
              ) : (
                <div className="grid gap-4 grid-cols-2 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5">
                  {tmdbSearchQuery.data!.map((item) => {
                    const poster = tmdbPosterUrl(item.poster_path, "w342");
                    return (
                      <button
                        key={`${item.media_type}-${item.tmdb_id}`}
                        type="button"
                        onClick={() => {
                          setActionBanner(null);
                          setExpandedRowIds({});
                          setSelectedItem(item);
                        }}
                        className="group flex flex-col overflow-hidden rounded-xl border border-slate-800 bg-slate-900/80 text-left transition hover:-translate-y-0.5 hover:border-indigo-500/60 hover:shadow-lg hover:shadow-indigo-950/30"
                      >
                        <div className="relative aspect-[2/3] w-full overflow-hidden bg-slate-950">
                          {poster ? (
                            <img
                              src={poster}
                              alt={item.title}
                              loading="lazy"
                              className="h-full w-full object-cover transition duration-300 group-hover:scale-105"
                            />
                          ) : (
                            <div className="flex h-full w-full items-center justify-center text-slate-700">
                              {item.media_type === "tv" ? (
                                <Tv className="h-10 w-10" />
                              ) : (
                                <Film className="h-10 w-10" />
                              )}
                            </div>
                          )}
                          <div className="absolute left-2 top-2">
                            <Badge
                              className={
                                item.media_type === "tv"
                                  ? "bg-sky-950/85 text-sky-300 ring-sky-500/40 backdrop-blur"
                                  : "bg-indigo-950/85 text-indigo-300 ring-indigo-500/40 backdrop-blur"
                              }
                            >
                              {item.media_type === "tv" ? "剧集" : "电影"}
                            </Badge>
                          </div>
                          {item.vote_average > 0 && (
                            <div className="absolute right-2 top-2 inline-flex items-center gap-0.5 rounded-md bg-slate-950/80 px-1.5 py-0.5 font-mono text-[11px] font-medium text-amber-300 ring-1 ring-amber-500/30 backdrop-blur">
                              <Star className="h-3 w-3 fill-amber-400 text-amber-400" />
                              {item.vote_average.toFixed(1)}
                            </div>
                          )}
                        </div>
                        <div className="flex flex-1 flex-col p-3">
                          <div className="line-clamp-1 text-sm font-medium text-white group-hover:text-indigo-300">
                            {item.title}
                          </div>
                          <div className="mt-0.5 flex items-center justify-between gap-1 text-[11px] text-slate-400">
                            <span className="truncate">{item.original_title || "—"}</span>
                            <span className="shrink-0 font-mono text-slate-500">
                              {item.year ?? ""}
                            </span>
                          </div>
                          {item.overview && (
                            <p className="mt-2 line-clamp-2 text-[11px] leading-relaxed text-slate-500">
                              {item.overview}
                            </p>
                          )}
                        </div>
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          )}
        </div>
      )}

      {/* TAB 2: LOCAL RSS FTS5 FAST SEARCH */}
      {activeTab === "rss" && (
        <div className="space-y-4">
          <form
            className="flex flex-wrap items-center gap-2.5 rounded-xl border border-slate-800 bg-slate-900/70 p-3.5"
            onSubmit={(e) => {
              e.preventDefault();
              setRssQuery(rssInput.trim());
            }}
          >
            <div className="relative min-w-[240px] flex-1">
              <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-slate-500" />
              <input
                type="text"
                value={rssInput}
                onChange={(e) => setRssInput(e.target.value)}
                placeholder="零风控查询本地 SQLite FTS5 RSS 缓存（留空显示最新入库 50 条）..."
                className="w-full rounded-lg border border-slate-700 bg-slate-950 py-2 pl-9 pr-3 text-sm text-slate-100 placeholder-slate-500 focus:border-indigo-500 focus:outline-none"
              />
            </div>
            <button
              type="submit"
              className="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white transition hover:bg-indigo-500"
            >
              <Rss className="h-3.5 w-3.5" />
              检索本地 RSS
            </button>
          </form>

          <div className="rounded-xl border border-slate-800 bg-slate-900/70">
            <div className="flex items-center justify-between border-b border-slate-800 px-5 py-3.5">
              <h3 className="text-sm font-medium text-white">
                本地 RSS 增量缓存{rssQuery ? ` · 关键词「${rssQuery}」` : " · 最新抓取"}
              </h3>
              <span className="text-xs text-slate-500">
                共 {rssSearchQuery.data?.length ?? 0} 条
              </span>
            </div>

            {rssSearchQuery.isLoading ? (
              <div className="p-8 text-center text-sm text-slate-400">正在查询本地 RSS 缓存...</div>
            ) : rssSearchQuery.error ? (
              <div className="p-6 text-sm text-rose-300">
                RSS 检索失败：{extractErrorMessage(rssSearchQuery.error)}
              </div>
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full text-left text-sm">
                  <thead className="border-b border-slate-800 bg-slate-950/40 text-xs text-slate-400">
                    {rssTable.getHeaderGroups().map((hg) => (
                      <tr key={hg.id}>
                        {hg.headers.map((header) => (
                          <th key={header.id} className="px-4 py-3 font-medium">
                            {flexRender(header.column.columnDef.header, header.getContext())}
                          </th>
                        ))}
                      </tr>
                    ))}
                  </thead>
                  <tbody className="divide-y divide-slate-800/70">
                    {rssTable.getRowModel().rows.length === 0 ? (
                      <tr>
                        <td colSpan={7} className="px-5 py-10 text-center text-xs text-slate-500">
                          本地 RSS 缓存中暂无匹配记录
                        </td>
                      </tr>
                    ) : (
                      rssTable.getRowModel().rows.map((row) => (
                        <tr key={row.id} className="hover:bg-slate-800/30">
                          {row.getVisibleCells().map((cell) => (
                            <td key={cell.id} className="px-4 py-3 align-top">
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
        </div>
      )}
    </div>
  );
}
