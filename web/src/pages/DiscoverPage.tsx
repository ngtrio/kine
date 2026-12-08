import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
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
  BookmarkCheck,
  BookmarkPlus,
  Check,
  ChevronDown,
  ChevronRight,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  Flame,
  Pause,
  Play,
  RefreshCw,
  Rss,
  Search,
  ShieldAlert,
  SlidersHorizontal,
  Sparkles,
  Star,
  X,
} from "lucide-react";
import {
  api,
  type MediaType,
  type RssTorrentRow,
  type ScoredTorrent,
  type SubscriptionWithEpisodes,
  type TmdbSearchResult,
} from "../api/client";
import { Badge } from "../components/Badge";
import { MediaPoster } from "../components/MediaPoster";
import { ScoreVuMeter } from "../components/ScoreVuMeter";
import { WatchlistSection, groupEpisodesBySeason } from "../components/WatchlistSection";
import {
  episodeStatusMeta,
  extractErrorMessage,
  formatBytes,
  formatDateTime,
  formatEpisodeCode,
  promoMeta,
} from "../lib/format";

const scoredColumnHelper = createColumnHelper<ScoredTorrent>();
const rssColumnHelper = createColumnHelper<RssTorrentRow>();

export type DiscoverTab = "tmdb" | "rss";
type TmdbFilterType = "all" | "movie" | "tv";
type TvPackFilter = "all" | "pack" | "episode";

interface DiscoverPageProps {
  initialTab?: DiscoverTab;
  initialQuery?: string;
  initialTmdbId?: number;
  initialMediaType?: MediaType;
  initialSeason?: number;
}

function torrentMatchesSeason(parsed: ScoredTorrent["parsed"], season: number): boolean {
  if (parsed.season == null) return false;
  const end = parsed.season_end != null && parsed.season_end >= parsed.season ? parsed.season_end : parsed.season;
  return season >= parsed.season && season <= end;
}

function formatSeasonBadge(parsed: ScoredTorrent["parsed"]): string | null {
  if (parsed.season == null) return null;
  const s = `S${String(parsed.season).padStart(2, "0")}`;
  if (parsed.episodes.length > 0) {
    const e1 = String(parsed.episodes[0]).padStart(2, "0");
    if (parsed.episodes.length > 1) {
      const e2 = String(parsed.episodes[parsed.episodes.length - 1]).padStart(2, "0");
      return `${s}E${e1}-E${e2}`;
    }
    return `${s}E${e1}`;
  }
  if (parsed.season_end != null && parsed.season_end > parsed.season) {
    return `${s}-S${String(parsed.season_end).padStart(2, "0")} 合集`;
  }
  return `${s} 全季`;
}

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

export function DiscoverPage({
  initialTab,
  initialQuery,
  initialTmdbId,
  initialMediaType,
  initialSeason,
}: DiscoverPageProps = {}) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [activeTab, setActiveTab] = useState<DiscoverTab>(initialTab ?? "tmdb");

  // TMDB Search state
  const [queryInput, setQueryInput] = useState(
    initialTab === "rss" ? "" : (initialQuery ?? ""),
  );
  const [submittedQuery, setSubmittedQuery] = useState(
    initialTab === "rss" ? "" : (initialQuery ?? ""),
  );
  const [mediaFilter, setMediaFilter] = useState<TmdbFilterType>("all");
  const [selectedItem, setSelectedItem] = useState<TmdbSearchResult | null>(() =>
    initialTmdbId
      ? {
          tmdb_id: initialTmdbId,
          media_type: initialMediaType ?? "movie",
          title: `TMDB #${initialTmdbId}`,
          original_title: null,
          year: null,
          overview: "",
          poster_path: null,
          vote_average: 0,
        }
      : null,
  );
  const [selectedSeason, setSelectedSeason] = useState<number | null>(() =>
    initialSeason !== undefined ? (initialSeason > 0 ? initialSeason : null) : null,
  );
  const [selectedEpisode, setSelectedEpisode] = useState<{ season: number; episode: number } | null>(
    null,
  );
  const [packFilter, setPackFilter] = useState<TvPackFilter>("all");
  const prevDeepLinkRef = useRef<{ tmdbId?: number; query?: string }>({
    tmdbId: initialTmdbId,
    query: initialQuery,
  });
  const preferredSeasonRef = useRef<{ tmdbId: number; season: number | null } | null>(null);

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
  const [rssInput, setRssInput] = useState(
    initialTab === "rss" ? (initialQuery ?? "") : "",
  );
  const [rssQuery, setRssQuery] = useState(
    initialTab === "rss" ? (initialQuery ?? "") : "",
  );

  // Sync deep-link URL search params (from Cmd+K Command Palette or Left Poster Dock)
  useEffect(() => {
    if (initialTab) setActiveTab(initialTab);
  }, [initialTab]);

  useEffect(() => {
    if (!initialQuery) return;
    if (initialTab === "rss") {
      setActiveTab("rss");
      setRssInput(initialQuery);
      setRssQuery(initialQuery);
    } else {
      setActiveTab("tmdb");
      setSelectedItem(null);
      setDirectKeyword(null);
      setQueryInput(initialQuery);
      setSubmittedQuery(initialQuery);
    }
  }, [initialQuery, initialTab]);

  useEffect(() => {
    if (!initialTmdbId) {
      if (prevDeepLinkRef.current.tmdbId && !initialQuery) {
        setSelectedItem(null);
        setDirectKeyword(null);
        setSelectedEpisode(null);
        setExpandedRowIds({});
      }
      prevDeepLinkRef.current = { tmdbId: initialTmdbId, query: initialQuery };
      return;
    }
    prevDeepLinkRef.current = { tmdbId: initialTmdbId, query: initialQuery };
    setActiveTab("tmdb");
    setDirectKeyword(null);
    setExpandedRowIds({});
    setPackFilter("all");
    setSelectedEpisode(null);
    if (initialSeason !== undefined) {
      setSelectedSeason(initialSeason > 0 ? initialSeason : null);
    }
    setSelectedItem({
      tmdb_id: initialTmdbId,
      media_type: initialMediaType ?? "movie",
      title: `TMDB #${initialTmdbId}`,
      original_title: null,
      year: null,
      overview: "",
      poster_path: null,
      vote_average: 0,
    });
  }, [initialTmdbId, initialMediaType, initialSeason, initialQuery]);

  const { data: profiles = [] } = useQuery({
    queryKey: ["scoring-profiles"],
    queryFn: api.listScoringProfiles,
  });

  const { data: downloaders = [] } = useQuery({
    queryKey: ["downloaders"],
    queryFn: api.listDownloaders,
  });

  const {
    data: subscriptions = [],
    isLoading: subsLoading,
    error: subsError,
  } = useQuery({
    queryKey: ["subscriptions"],
    queryFn: api.listSubscriptions,
    refetchInterval: 30_000,
  });

  useEffect(() => {
    if (profileId === undefined && profiles.length > 0) {
      const def = profiles.find((p) => p.is_default) ?? profiles[0];
      setProfileId(def.id);
    }
  }, [profiles, profileId]);

  useEffect(() => {
    if (downloaderId === undefined && downloaders.length > 0) {
      const def =
        downloaders.find((d) => d.is_default && d.enabled) ??
        downloaders.find((d) => d.enabled);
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

  // Auto-select season when TV detail loads (respecting URL deep-link or existing subscriptions)
  useEffect(() => {
    const detail = tmdbDetailQuery.data;
    if (!detail) return;
    setPackFilter("all");
    if (detail.media_type === "tv" && detail.seasons.length > 0) {
      if (preferredSeasonRef.current && preferredSeasonRef.current.tmdbId === detail.tmdb_id) {
        setSelectedSeason(preferredSeasonRef.current.season);
        return;
      }
      if (initialSeason !== undefined && initialTmdbId === detail.tmdb_id) {
        setSelectedSeason(initialSeason > 0 ? initialSeason : null);
        return;
      }
      const existingTvSubs = subscriptions.filter(
        (s) => s.tmdb_id === detail.tmdb_id && s.media_type === "tv",
      );
      if (existingTvSubs.some((s) => s.season_number == null)) {
        setSelectedSeason(null);
        return;
      }
      const existingSeasons = existingTvSubs
        .map((s) => s.season_number)
        .filter((n): n is number => n != null)
        .sort((a, b) => b - a);
      if (existingSeasons.length > 0) {
        setSelectedSeason(existingSeasons[0]);
        return;
      }
      const regular = detail.seasons.filter((s) => s.season_number > 0);
      const latest = regular.length > 0 ? regular[regular.length - 1] : detail.seasons[0];
      setSelectedSeason(latest.season_number);
    } else {
      setSelectedSeason(null);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tmdbDetailQuery.data?.tmdb_id, tmdbDetailQuery.data?.media_type, initialTmdbId, initialSeason]);

  // Multi-site Torrent Search mutation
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
      await queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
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
        text: `已添加订阅：「${sub.title}」${sub.season_number != null ? `（第 ${sub.season_number} 季）` : sub.media_type === "tv" ? "（整剧全季）" : ""}`,
      });
      await queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => {
      setActionBanner({ ok: false, text: extractErrorMessage(err, "添加订阅失败") });
    },
  });

  const unsubscribeMutation = useMutation({
    mutationFn: (sub: SubscriptionWithEpisodes) => api.deleteSubscription(sub.id).then(() => sub),
    onSuccess: async (sub) => {
      setActionBanner({
        ok: true,
        text: `已取消订阅：「${sub.title}」${sub.season_number != null ? `（第 ${sub.season_number} 季）` : sub.media_type === "tv" ? "（整剧全季）" : ""}`,
      });
      await queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => {
      setActionBanner({ ok: false, text: extractErrorMessage(err, "取消订阅失败") });
    },
  });

  const switchToWholeSeriesMutation = useMutation({
    mutationFn: (sub: SubscriptionWithEpisodes) =>
      api.updateSubscription(sub.id, { season_number: null }),
    onSuccess: async (sub) => {
      setActionBanner({
        ok: true,
        text: `已将「${sub.title}」切换为整剧（全季）追新订阅`,
      });
      await queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => {
      setActionBanner({ ok: false, text: extractErrorMessage(err, "切换订阅范围失败") });
    },
  });

  const toggleSubPauseMutation = useMutation({
    mutationFn: (sub: SubscriptionWithEpisodes) =>
      api.updateSubscription(sub.id, {
        status: sub.status === "paused" ? "active" : "paused",
      }),
    onSuccess: async (sub) => {
      setActionBanner({
        ok: true,
        text: sub.status === "paused" ? `已暂停追新：「${sub.title}」` : `已恢复追新：「${sub.title}」`,
      });
      await queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => {
      setActionBanner({ ok: false, text: extractErrorMessage(err, "更新订阅状态失败") });
    },
  });

  const syncDetailSubMutation = useMutation({
    mutationFn: (subId: number) => api.syncSubscription(subId),
    onSuccess: async (res) => {
      setActionBanner({
        ok: true,
        text: `${res.message}（命中 ${res.matched} · 推送 ${res.pushed}）`,
      });
      await queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
      await queryClient.invalidateQueries({ queryKey: ["downloads"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => {
      setActionBanner({ ok: false, text: extractErrorMessage(err, "巡检新 RSS 失败") });
    },
  });

  // Local RSS query
  const rssSearchQuery = useQuery({
    queryKey: ["rss-search", rssQuery],
    queryFn: () => api.searchRss(rssQuery, 50),
    enabled: activeTab === "rss",
  });

  const currentMediaType: MediaType | null = selectedItem
    ? (detail?.media_type ?? selectedItem.media_type) === "tv"
      ? "tv"
      : "movie"
    : null;
  const currentTmdbId = detail?.tmdb_id ?? selectedItem?.tmdb_id ?? null;
  const isTvSelection = currentMediaType === "tv";

  const itemSubscriptions = useMemo(() => {
    if (!currentTmdbId || !currentMediaType) return [];
    return subscriptions.filter(
      (s) => s.tmdb_id === currentTmdbId && s.media_type === currentMediaType,
    );
  }, [subscriptions, currentTmdbId, currentMediaType]);

  const wholeSeriesSub = useMemo(
    () => (isTvSelection ? (itemSubscriptions.find((s) => s.season_number == null) ?? null) : null),
    [isTvSelection, itemSubscriptions],
  );

  const exactSub = useMemo(() => {
    if (currentMediaType === "movie") return itemSubscriptions[0] ?? null;
    if (isTvSelection) {
      return itemSubscriptions.find((s) => s.season_number === selectedSeason) ?? null;
    }
    return null;
  }, [currentMediaType, isTvSelection, itemSubscriptions, selectedSeason]);

  const singleSeasonSubs = useMemo(
    () => (isTvSelection ? itemSubscriptions.filter((s) => s.season_number != null) : []),
    [isTvSelection, itemSubscriptions],
  );

  const activeManagedSub = exactSub ?? wholeSeriesSub;

  const detailSeasonGroups = useMemo(() => {
    if (!isTvSelection || itemSubscriptions.length === 0) return [];
    const mergedByKey = new Map<string, SubscriptionWithEpisodes["episodes"][number]>();
    for (const sub of itemSubscriptions) {
      for (const ep of sub.episodes) {
        if (selectedSeason != null && ep.season !== selectedSeason) continue;
        const k = `${ep.season}:${ep.episode}`;
        if (!mergedByKey.has(k)) mergedByKey.set(k, ep);
      }
    }
    return groupEpisodesBySeason(Array.from(mergedByKey.values()));
  }, [isTvSelection, itemSubscriptions, selectedSeason]);

  const subscribedKeySet = useMemo(() => {
    const set = new Set<string>();
    for (const s of subscriptions) {
      set.add(`${s.media_type}:${s.tmdb_id}`);
    }
    return set;
  }, [subscriptions]);

  const rawScoredResults = searchTorrentsMutation.data?.results ?? [];
  const siteErrors = searchTorrentsMutation.data?.site_errors ?? [];

  const seasonResultCounts = useMemo(() => {
    const counts = new Map<number, number>();
    if (!isTvSelection) return counts;
    for (const r of rawScoredResults) {
      if (r.parsed.season == null) continue;
      const start = r.parsed.season;
      const end = r.parsed.season_end != null && r.parsed.season_end >= start ? r.parsed.season_end : start;
      for (let s = start; s <= end; s++) {
        counts.set(s, (counts.get(s) ?? 0) + 1);
      }
    }
    return counts;
  }, [rawScoredResults, isTvSelection]);

  const scopedResults = useMemo(() => {
    if (!isTvSelection) return rawScoredResults;
    return rawScoredResults.filter((r) => {
      if (selectedSeason != null && !torrentMatchesSeason(r.parsed, selectedSeason)) {
        return false;
      }
      if (selectedEpisode != null) {
        if (!torrentMatchesSeason(r.parsed, selectedEpisode.season)) return false;
        if (r.parsed.episodes.length > 0 && !r.parsed.episodes.includes(selectedEpisode.episode)) {
          return false;
        }
      }
      if (packFilter === "pack") {
        return r.parsed.season != null && r.parsed.episodes.length === 0;
      }
      if (packFilter === "episode") {
        return r.parsed.episodes.length > 0;
      }
      return true;
    });
  }, [rawScoredResults, isTvSelection, selectedSeason, selectedEpisode, packFilter]);

  const passedCount = useMemo(
    () => scopedResults.filter((r) => r.passed).length,
    [scopedResults],
  );
  const rejectedCount = scopedResults.length - passedCount;

  const visibleResults = useMemo(() => {
    if (showRejected) return scopedResults;
    return scopedResults.filter((r) => r.passed);
  }, [scopedResults, showRejected]);

  const topScoreKey = useMemo(() => {
    let best: ScoredTorrent | null = null;
    for (const r of scopedResults) {
      if (!r.passed) continue;
      if (!best || r.total_score > best.total_score) best = r;
    }
    return best ? `${best.item.site_id}:${best.item.site_torrent_id}` : null;
  }, [scopedResults]);

  const maxScoreCeiling = useMemo(() => {
    let max = 100;
    for (const r of scopedResults) {
      if (r.total_score > max) max = r.total_score;
    }
    return max;
  }, [scopedResults]);

  const toggleExpand = (key: string) => {
    setExpandedRowIds((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  const scoredColumns = useMemo(
    () => [
      scoredColumnHelper.accessor("total_score", {
        id: "total_score",
        header: "评分 / VU",
        cell: (info) => {
          const row = info.row.original;
          const rowKey = `${row.item.site_id}:${row.item.site_torrent_id}`;
          const expanded = !!expandedRowIds[rowKey];
          const isTop = topScoreKey === rowKey;
          return (
            <div className="group relative min-w-[100px]">
              <button
                type="button"
                onClick={() => toggleExpand(rowKey)}
                className="space-y-1.5 text-left"
              >
                <div className="flex items-center gap-1 font-tech">
                  <span
                    className={`text-lg font-bold leading-none ${
                      !row.passed
                        ? "text-kine-crimson-text line-through"
                        : isTop
                          ? "text-kine-accent"
                          : "text-kine-ink"
                    }`}
                  >
                    {row.total_score.toFixed(1)}
                  </span>
                  {expanded ? (
                    <ChevronDown className="h-3.5 w-3.5 text-kine-muted" />
                  ) : (
                    <ChevronRight className="h-3.5 w-3.5 text-kine-muted" />
                  )}
                </div>
                <ScoreVuMeter
                  score={row.total_score}
                  passed={row.passed}
                  scaleMax={maxScoreCeiling}
                />
              </button>

              {/* Hover Quick Breakdown Popover */}
              <div className="pointer-events-none invisible absolute left-0 top-full z-30 mt-2 w-68 rounded border border-kine-line/18 bg-kine-surface p-3 text-xs opacity-0 shadow-2xl transition group-hover:visible group-hover:opacity-100">
                <div className="mb-2 flex items-center justify-between border-b border-kine-line/10 pb-1.5 font-tech text-[11px] text-kine-ink">
                  <span>SCORE BREAKDOWN</span>
                  <span className="text-kine-accent">{row.total_score.toFixed(1)}</span>
                </div>
                {!row.passed && row.reject_reasons.length > 0 && (
                  <div className="mb-2 space-y-1 rounded-[2px] border border-kine-crimson/35 bg-kine-crimson/12 p-2 text-[11px] text-kine-crimson-text">
                    <div className="font-medium">硬过滤淘汰：</div>
                    {row.reject_reasons.map((r, idx) => (
                      <div key={idx}>• {r}</div>
                    ))}
                  </div>
                )}
                {row.breakdown.length === 0 ? (
                  <div className="text-[11px] text-kine-faint">无得分项</div>
                ) : (
                  <div className="space-y-1">
                    {row.breakdown.map((f, idx) => (
                      <div
                        key={idx}
                        className="flex items-center justify-between gap-2 text-[11px]"
                      >
                        <span className="truncate text-kine-secondary">
                          <span className="text-kine-muted">{dimensionLabel(f.dimension)} · </span>
                          {f.label}
                        </span>
                        <span
                          className={`shrink-0 font-tech ${
                            f.points >= 0 ? "text-kine-accent" : "text-kine-crimson-text"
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
        header: "种子标题 / 规格铭牌",
        enableSorting: false,
        cell: (info) => {
          const { item, parsed, passed, reject_reasons } = info.row.original;
          const rowKey = `${item.site_id}:${item.site_torrent_id}`;
          const isTop = topScoreKey === rowKey;
          const pm = promoMeta(item.promo);
          const specParts = [
            parsed.resolution,
            parsed.source,
            parsed.hdr,
            parsed.audio,
            parsed.release_group,
            parsed.has_chinese_sub ? "中字" : null,
          ].filter(Boolean) as string[];

          return (
            <div className="max-w-2xl space-y-1.5">
              <div className="flex flex-wrap items-start gap-1.5">
                {isTop && (
                  <Badge className="bg-kine-accent/18 text-kine-accent-text ring-kine-accent/40 font-tech">
                    <Sparkles className="h-2.5 w-2.5" /> TOP PICK
                  </Badge>
                )}
                <span
                  className={`font-tech break-all text-xs leading-snug ${
                    passed ? "text-kine-ink" : "text-kine-muted"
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
                    className="mt-0.5 shrink-0 text-kine-faint transition hover:text-kine-accent"
                  >
                    <ExternalLink className="h-3.5 w-3.5" />
                  </a>
                )}
              </div>

              {item.subtitle && (
                <div className="text-[11px] leading-snug text-kine-secondary">{item.subtitle}</div>
              )}

              {/* Monochrome Blu-ray Back-Cover Spec Plate */}
              <div className="flex flex-wrap items-center gap-1.5 pt-0.5 font-tech text-[10px]">
                <span className="rounded-[2px] border border-kine-line/20 bg-kine-bg px-1.5 py-0.5 uppercase text-kine-body">
                  {item.site_code}
                </span>

                {specParts.length > 0 && (
                  <span className="tracking-wide text-kine-secondary">
                    {specParts.join(" · ")}
                  </span>
                )}

                {formatSeasonBadge(parsed) && (
                  <Badge className="bg-kine-surface-2 text-kine-body ring-kine-line/15 font-tech">
                    {formatSeasonBadge(parsed)}
                  </Badge>
                )}

                {pm && <Badge className={pm.className}>{pm.label}</Badge>}

                {item.has_hr && (
                  <Badge className="bg-kine-crimson/18 text-kine-crimson-text ring-kine-crimson/40 font-tech">
                    <ShieldAlert className="h-3 w-3" /> H&amp;R
                  </Badge>
                )}

                {!passed && reject_reasons.length > 0 && (
                  <Badge className="bg-kine-crimson/14 text-kine-crimson-text ring-kine-crimson/35">
                    淘汰: {reject_reasons[0]}
                  </Badge>
                )}
              </div>
            </div>
          );
        },
      }),
      scoredColumnHelper.accessor((r) => r.item.size_bytes, {
        id: "size_bytes",
        header: "体积",
        cell: (info) => (
          <span className="whitespace-nowrap font-tech text-xs text-kine-ink">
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
            <div className="whitespace-nowrap font-tech text-xs">
              <span className={item.seeders > 0 ? "text-kine-sage" : "text-kine-crimson-text"}>
                {item.seeders}
              </span>
              <span className="text-kine-faint"> / {item.leechers}</span>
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
          const isTop = topScoreKey === key;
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
              className={`inline-flex items-center gap-1.5 whitespace-nowrap rounded px-3 py-1.5 text-xs font-medium transition ${
                isPushed
                  ? "bg-kine-sage/15 text-kine-sage-text ring-1 ring-kine-sage/35"
                  : isTop
                    ? "bg-kine-accent font-semibold text-kine-on-accent hover:bg-kine-accent-hover disabled:opacity-45"
                    : "border border-kine-line/18 bg-kine-surface-2 text-kine-body hover:border-kine-accent hover:text-kine-accent-text disabled:opacity-45"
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
    [
      expandedRowIds,
      pushingKey,
      pushedKeys,
      pushMutation,
      detail,
      selectedItem,
      topScoreKey,
      maxScoreCeiling,
    ],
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
        header: "标题 / 规格铭牌",
        cell: (info) => {
          const row = info.row.original;
          const pm = promoMeta(row.promo);
          const specParts = [
            row.parsed?.resolution,
            row.parsed?.source,
            row.parsed?.hdr,
            row.parsed?.release_group,
            row.parsed?.has_chinese_sub ? "中字" : null,
          ].filter(Boolean) as string[];

          return (
            <div className="max-w-2xl space-y-1">
              <div className="flex items-start gap-1.5">
                <span className="font-tech break-all text-xs text-kine-ink">{row.title}</span>
                {row.details_url && (
                  <a
                    href={row.details_url}
                    target="_blank"
                    rel="noreferrer"
                    className="mt-0.5 shrink-0 text-kine-faint hover:text-kine-accent"
                  >
                    <ExternalLink className="h-3.5 w-3.5" />
                  </a>
                )}
              </div>
              {row.subtitle && <div className="text-[11px] text-kine-secondary">{row.subtitle}</div>}
              <div className="flex flex-wrap items-center gap-1.5 pt-0.5 font-tech text-[10px]">
                <span className="rounded-[2px] border border-kine-line/20 bg-kine-bg px-1.5 py-0.5 uppercase text-kine-body">
                  {row.site_code}
                </span>
                {row.imdb_id && (
                  <span className="text-kine-accent/90">{row.imdb_id}</span>
                )}
                {specParts.length > 0 && (
                  <span className="text-kine-secondary">{specParts.join(" · ")}</span>
                )}
                {row.parsed?.season != null && (
                  <Badge className="bg-kine-surface-2 text-kine-body ring-kine-line/15 font-tech">
                    {formatEpisodeCode(row.parsed.season, row.parsed.episodes[0] ?? null)}
                  </Badge>
                )}
                {pm && <Badge className={pm.className}>{pm.label}</Badge>}
                {row.has_hr && (
                  <Badge className="bg-kine-crimson/18 text-kine-crimson-text ring-kine-crimson/40 font-tech">
                    H&amp;R
                  </Badge>
                )}
              </div>
            </div>
          );
        },
      }),
      rssColumnHelper.accessor("size_bytes", {
        header: "体积",
        cell: (info) => (
          <span className="whitespace-nowrap font-tech text-xs text-kine-ink">
            {formatBytes(info.getValue())}
          </span>
        ),
      }),
      rssColumnHelper.accessor("seeders", {
        header: "做种",
        cell: (info) => (
          <span className="font-tech text-xs text-kine-sage">{info.getValue()}</span>
        ),
      }),
      rssColumnHelper.accessor("fetched_at", {
        header: "抓取时间",
        cell: (info) => (
          <span className="whitespace-nowrap font-tech text-[11px] text-kine-muted">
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
              className={`inline-flex items-center gap-1 whitespace-nowrap rounded px-2.5 py-1.5 text-xs font-medium transition ${
                isPushed
                  ? "bg-kine-sage/15 text-kine-sage-text ring-1 ring-kine-sage/35"
                  : "border border-kine-line/18 bg-kine-surface-2 text-kine-body hover:border-kine-accent hover:text-kine-accent-text disabled:opacity-45"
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
    <div className="divide-y divide-kine-line/10">
      {/* Page Header & Mode Switcher */}
      <div className="flex flex-wrap items-center justify-between gap-3 bg-kine-surface px-5 py-4">
        <div>
          <div className="font-tech text-[10px] uppercase tracking-[0.22em] text-kine-accent">
            02 // CURATION &amp; WATCHLIST
          </div>
          <h2 className="mt-0.5 font-editorial text-xl text-kine-ink">选片与追新片单</h2>
        </div>
        <div className="inline-flex rounded border border-kine-line/14 bg-kine-bg p-0.5">
          <button
            type="button"
            onClick={() => setActiveTab("tmdb")}
            className={`inline-flex items-center gap-1.5 rounded-[3px] px-3 py-1.5 text-xs font-medium transition ${
              activeTab === "tmdb"
                ? "bg-kine-accent text-kine-on-accent"
                : "text-kine-muted hover:text-kine-body"
            }`}
          >
            <Sparkles className="h-3.5 w-3.5" />
            选片 · 片单
            {subscriptions.length > 0 && (
              <span
                className={`rounded-[2px] px-1.5 py-0.5 font-tech text-[10px] ${
                  activeTab === "tmdb"
                    ? "bg-kine-on-accent/18 text-kine-on-accent"
                    : "bg-kine-surface text-kine-muted"
                }`}
              >
                {subscriptions.length}
              </span>
            )}
          </button>
          <button
            type="button"
            onClick={() => setActiveTab("rss")}
            className={`inline-flex items-center gap-1.5 rounded-[3px] px-3 py-1.5 text-xs font-medium transition ${
              activeTab === "rss"
                ? "bg-kine-accent text-kine-on-accent"
                : "text-kine-muted hover:text-kine-body"
            }`}
          >
            <Rss className="h-3.5 w-3.5" />
            本地 RSS 缓存
          </button>
        </div>
      </div>

      {actionBanner && (
        <div
          className={`flex items-center justify-between px-5 py-2.5 text-xs ${
            actionBanner.ok
              ? "bg-kine-banner-ok text-kine-sage-text"
              : "bg-kine-banner-err text-kine-crimson-text"
          }`}
        >
          <span>{actionBanner.text}</span>
          <button
            type="button"
            onClick={() => setActionBanner(null)}
            className="font-tech text-[10px] text-kine-secondary hover:text-kine-ink"
          >
            关闭
          </button>
        </div>
      )}

      {/* TAB 1: TMDB DISCOVER & MULTI-SITE SCORED SEARCH */}
      {activeTab === "tmdb" && (
        <div className="divide-y divide-kine-line/10">
          {/* Flush Hairline Search Bar */}
          <form
            className="flex flex-wrap items-center gap-2.5 bg-kine-dock px-5 py-3.5"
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
              <Search className="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-kine-muted" />
              <input
                type="text"
                value={queryInput}
                onChange={(e) => setQueryInput(e.target.value)}
                placeholder="输入影片中文名、原名或年份，例如：沙丘、Dune、繁花..."
                className="kine-input h-9 pl-9 pr-8"
              />
              {(queryInput || submittedQuery) && (
                <button
                  type="button"
                  title="清空搜索并返回片单"
                  onClick={() => {
                    setQueryInput("");
                    setSubmittedQuery("");
                    setSelectedItem(null);
                    setDirectKeyword(null);
                    setSelectedEpisode(null);
                    void navigate({ to: "/discover", search: {}, replace: true });
                  }}
                  className="absolute right-2.5 top-1/2 -translate-y-1/2 rounded p-0.5 text-kine-muted transition hover:text-kine-ink"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              )}
            </div>

            <div className="inline-flex h-9 items-center rounded border border-kine-line/14 bg-kine-bg p-0.5 text-xs">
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
                  className={`h-full rounded-[2px] px-3 font-medium transition ${
                    mediaFilter === opt.id
                      ? "bg-kine-accent/18 text-kine-accent-text"
                      : "text-kine-muted hover:text-kine-body"
                  }`}
                >
                  {opt.label}
                </button>
              ))}
            </div>

            <button type="submit" className="kine-btn-primary h-9 px-4">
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
              className="kine-btn-ghost h-9 px-3.5"
            >
              <Flame className="h-3.5 w-3.5 text-kine-accent" />
              直搜 PT 站
            </button>
          </form>

          {/* Detail + Scored Results Workspace */}
          {showingScoredView ? (
            <div className="divide-y divide-kine-line/10">
              {/* Control Bar */}
              <div className="flex flex-wrap items-center justify-between gap-2 bg-kine-surface px-5 py-3">
                <button
                  type="button"
                  onClick={() => {
                    setSelectedItem(null);
                    setDirectKeyword(null);
                    setSelectedEpisode(null);
                    setExpandedRowIds({});
                    if (initialTmdbId) {
                      void navigate({ to: "/discover", search: {}, replace: true });
                    }
                  }}
                  className="kine-btn-ghost py-1.5"
                >
                  <ArrowLeft className="h-3.5 w-3.5" />
                  {submittedQuery ? "返回搜索结果" : "返回我的片单"}
                </button>

                <div className="flex flex-wrap items-center gap-2">
                  <div className="inline-flex items-center gap-1.5 text-xs text-kine-secondary">
                    <SlidersHorizontal className="h-3.5 w-3.5 text-kine-accent" />
                    <select
                      value={profileId ?? ""}
                      onChange={(e) =>
                        setProfileId(e.target.value ? Number(e.target.value) : undefined)
                      }
                      className="kine-select"
                    >
                      {profiles.map((p) => (
                        <option key={p.id} value={p.id}>
                          档位：{p.name}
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
                      className="kine-select"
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
                    className="kine-btn-ghost py-1.5"
                  >
                    <RefreshCw
                      className={`h-3.5 w-3.5 ${searchTorrentsMutation.isPending ? "animate-spin" : ""}`}
                    />
                    实时重搜
                  </button>
                </div>
              </div>

              {/* TMDB Detail Ambient Spotlight Header */}
              {selectedItem && (
                <div className="relative overflow-hidden bg-kine-surface px-5 py-5">
                  <div
                    className="pointer-events-none absolute -right-20 -top-20 h-60 w-60 rounded-full opacity-18 blur-3xl"
                    style={{ background: "var(--kine-accent)" }}
                  />
                  <div className="relative z-10 flex flex-col gap-5 sm:flex-row">
                    <div className="h-36 w-24 shrink-0 overflow-hidden rounded-[2px] border border-kine-line/15 bg-kine-bg p-0.5">
                      <MediaPoster
                        title={detail?.title ?? selectedItem.title}
                        originalTitle={detail?.original_title ?? selectedItem.original_title}
                        year={detail?.year ?? selectedItem.year}
                        mediaType={detail?.media_type ?? selectedItem.media_type}
                        posterPath={detail?.poster_path ?? selectedItem.poster_path}
                        size="w185"
                        compact
                        className="h-full w-full"
                      />
                    </div>

                    <div className="min-w-0 flex-1 space-y-2.5">
                      <div className="flex flex-wrap items-start justify-between gap-3">
                        <div className="space-y-1">
                          <div className="flex flex-wrap items-baseline gap-2.5">
                            <h3 className="font-editorial text-2xl text-kine-ink">
                              {detail?.title ?? selectedItem.title}
                            </h3>
                            {(detail?.year ?? selectedItem.year) && (
                              <span className="font-tech text-xs text-kine-muted">
                                ({detail?.year ?? selectedItem.year})
                              </span>
                            )}
                            <Badge className="bg-kine-surface-2 text-kine-body ring-kine-line/15 font-tech">
                              {(detail?.media_type ?? selectedItem.media_type) === "tv"
                                ? "TV SERIES"
                                : "FILM"}
                            </Badge>
                            {detail?.imdb_id && (
                              <Badge className="bg-kine-accent/14 text-kine-accent-text ring-kine-accent/35 font-tech">
                                {detail.imdb_id}
                              </Badge>
                            )}
                          </div>
                          <div className="font-tech text-[11px] text-kine-muted">
                            {(detail?.original_title ?? selectedItem.original_title) && (
                              <span className="font-editorial italic text-xs text-kine-secondary">
                                {detail?.original_title ?? selectedItem.original_title} ·{" "}
                              </span>
                            )}
                            TMDB #{selectedItem.tmdb_id}
                          </div>
                        </div>

                        <div className="flex flex-wrap items-center gap-2">
                          {detail?.media_type === "tv" && detail.seasons.length > 0 && (
                            <select
                              value={selectedSeason ?? ""}
                              onChange={(e) => {
                                setSelectedSeason(e.target.value ? Number(e.target.value) : null);
                                setSelectedEpisode(null);
                              }}
                              className="kine-select"
                            >
                              <option value="">
                                整剧（全季）
                                {rawScoredResults.length > 0 ? ` · ${rawScoredResults.length} 种` : ""}
                                {wholeSeriesSub ? " · 追新中" : ""}
                              </option>
                              {detail.seasons.map((s) => {
                                const seasonCount = seasonResultCounts.get(s.season_number);
                                const isSeasonSubbed =
                                  wholeSeriesSub != null ||
                                  itemSubscriptions.some((sub) => sub.season_number === s.season_number);
                                return (
                                  <option key={s.season_number} value={s.season_number}>
                                    {s.name}（S{String(s.season_number).padStart(2, "0")} ·{" "}
                                    {s.episode_count} 集
                                    {rawScoredResults.length > 0 ? ` · ${seasonCount ?? 0} 种` : ""}
                                    {isSeasonSubbed ? " · 追新中" : ""}）
                                  </option>
                                );
                              })}
                            </select>
                          )}

                          {activeManagedSub && (
                            <>
                              <button
                                type="button"
                                disabled={syncDetailSubMutation.isPending}
                                onClick={() => {
                                  setActionBanner(null);
                                  syncDetailSubMutation.mutate(activeManagedSub.id);
                                }}
                                title="检查订阅后新同步到本地的 RSS 缓存"
                                className="kine-btn-ghost py-1.5"
                              >
                                <RefreshCw
                                  className={`h-3.5 w-3.5 ${syncDetailSubMutation.isPending ? "animate-spin" : ""}`}
                                />
                                巡检新 RSS
                              </button>
                              {activeManagedSub.status !== "completed" && (
                                <button
                                  type="button"
                                  disabled={toggleSubPauseMutation.isPending}
                                  onClick={() => {
                                    setActionBanner(null);
                                    toggleSubPauseMutation.mutate(activeManagedSub);
                                  }}
                                  className="kine-btn-ghost py-1.5"
                                >
                                  {activeManagedSub.status === "paused" ? (
                                    <>
                                      <Play className="h-3.5 w-3.5 text-kine-sage" /> 恢复追新
                                    </>
                                  ) : (
                                    <>
                                      <Pause className="h-3.5 w-3.5 text-kine-accent" /> 暂停
                                    </>
                                  )}
                                </button>
                              )}
                            </>
                          )}

                          {exactSub ? (
                            <button
                              type="button"
                              disabled={unsubscribeMutation.isPending}
                              onClick={() => {
                                setActionBanner(null);
                                unsubscribeMutation.mutate(exactSub);
                              }}
                              title="追新仅自动抓取订阅后新发布的 RSS 资源，点击可取消追新"
                              className="kine-btn-ghost border-kine-sage/45 bg-kine-sage/10 py-1.5 text-kine-sage-text hover:border-kine-crimson/60 hover:bg-kine-crimson/12 hover:text-kine-crimson-text"
                            >
                              <BookmarkCheck className="h-3.5 w-3.5" />
                              {unsubscribeMutation.isPending
                                ? "取消中..."
                                : isTvSelection
                                  ? selectedSeason != null
                                    ? `取消 S${String(selectedSeason).padStart(2, "0")} 追新`
                                    : "取消全季追新"
                                  : "取消追新"}
                            </button>
                          ) : wholeSeriesSub ? (
                            <button
                              type="button"
                              disabled={unsubscribeMutation.isPending}
                              onClick={() => {
                                setActionBanner(null);
                                unsubscribeMutation.mutate(wholeSeriesSub);
                              }}
                              title="当前已开启整剧（全季）追新，点击可取消整剧追新"
                              className="kine-btn-ghost border-kine-sage/45 bg-kine-sage/10 py-1.5 text-kine-sage-text hover:border-kine-crimson/60 hover:bg-kine-crimson/12 hover:text-kine-crimson-text"
                            >
                              <BookmarkCheck className="h-3.5 w-3.5" />
                              {unsubscribeMutation.isPending ? "取消中..." : "已整剧追新 · 取消"}
                            </button>
                          ) : isTvSelection && selectedSeason == null && singleSeasonSubs.length === 1 ? (
                            <button
                              type="button"
                              disabled={switchToWholeSeriesMutation.isPending}
                              onClick={() => {
                                setActionBanner(null);
                                switchToWholeSeriesMutation.mutate(singleSeasonSubs[0]);
                              }}
                              title={`当前已订阅 S${String(singleSeasonSubs[0].season_number).padStart(2, "0")}，点击切换为整剧（全季）追新`}
                              className="kine-btn-primary py-1.5"
                            >
                              <BookmarkPlus className="h-3.5 w-3.5" />
                              {switchToWholeSeriesMutation.isPending
                                ? "切换中..."
                                : "切换为整剧追新"}
                            </button>
                          ) : isTvSelection && selectedSeason == null && singleSeasonSubs.length > 1 ? (
                            <Badge className="bg-kine-sage/12 px-2.5 py-1.5 text-kine-sage-text ring-kine-sage/35 font-tech">
                              已分季追新（
                              {singleSeasonSubs
                                .map((s) => `S${String(s.season_number).padStart(2, "0")}`)
                                .join(" / ")}
                              ）
                            </Badge>
                          ) : (
                            <button
                              type="button"
                              disabled={subscribeMutation.isPending}
                              onClick={() => {
                                setActionBanner(null);
                                subscribeMutation.mutate();
                              }}
                              title="仅自动抓取订阅后新发布的 RSS 资源，不会自动下载历史老种"
                              className="kine-btn-primary py-1.5"
                            >
                              <BookmarkPlus className="h-3.5 w-3.5" />
                              {subscribeMutation.isPending
                                ? "订阅中..."
                                : isTvSelection
                                  ? selectedSeason != null
                                    ? `追新 S${String(selectedSeason).padStart(2, "0")}`
                                    : "追新全季"
                                  : "追新订阅"}
                            </button>
                          )}
                        </div>
                      </div>

                      {tmdbDetailQuery.isLoading ? (
                        <div className="font-tech text-xs text-kine-muted">
                          正在加载 TMDB 详情与 IMDb ID...
                        </div>
                      ) : tmdbDetailQuery.error ? (
                        <div className="text-xs text-kine-crimson-text">
                          获取详情失败：{extractErrorMessage(tmdbDetailQuery.error)}
                        </div>
                      ) : (
                        <p className="line-clamp-3 max-w-4xl text-xs leading-relaxed text-kine-secondary">
                          {detail?.overview || selectedItem.overview || "暂无简介"}
                        </p>
                      )}

                      {activeManagedSub && (
                        <div className="font-tech text-[10px] text-kine-muted">
                          追新规则：仅自动匹配订阅后新同步的 RSS 资源（不倒查老种）；历史片源请直接在下方选种表手动推种。
                        </div>
                      )}
                    </div>
                  </div>

                  {/* Embedded Interactive Per-Season Episode Matrix (when subscribed TV show) */}
                  {detailSeasonGroups.length > 0 && (
                    <div className="relative z-10 mt-4 space-y-2.5 rounded border border-kine-line/10 bg-kine-bg/90 p-3.5">
                      <div className="flex flex-wrap items-center justify-between gap-2 font-tech text-[10px] text-kine-muted">
                        <span className="uppercase tracking-[0.16em] text-kine-secondary">
                          剧集进度矩阵 · 点击单集可联动过滤下方候选种子
                        </span>
                        <div className="flex flex-wrap items-center gap-3">
                          <span className="inline-flex items-center gap-1">
                            <span className="h-2 w-2 rounded-[1px] bg-kine-sage" /> EMBY 已有
                          </span>
                          <span className="inline-flex items-center gap-1">
                            <span className="h-2 w-2 rounded-[1px] border border-kine-sage/50 bg-kine-sage/20" /> 已硬链
                          </span>
                          <span className="inline-flex items-center gap-1">
                            <span className="h-2 w-2 rounded-[1px] bg-kine-accent" /> 下载中
                          </span>
                          <span className="inline-flex items-center gap-1">
                            <span className="h-2 w-2 rounded-[1px] border border-dashed border-kine-line/25" /> 缺失
                          </span>
                        </div>
                      </div>

                      <div className="divide-y divide-kine-line/8">
                        {detailSeasonGroups.map(({ season, episodes, summary }) => (
                          <div key={season} className="space-y-2 py-2 first:pt-0 last:pb-0">
                            <div className="flex flex-wrap items-center justify-between gap-2 font-tech text-[11px]">
                              <div className="flex items-center gap-2">
                                <span className="rounded-[2px] border border-kine-line/18 bg-kine-surface px-1.5 py-0.5 text-[10px] font-semibold text-kine-accent-text">
                                  S{String(season).padStart(2, "0")}
                                </span>
                                <span className="text-kine-body">
                                  {summary.done} / {summary.total}{" "}
                                  <span className="text-kine-accent">({summary.pct}%)</span>
                                </span>
                              </div>
                              <div className="flex flex-wrap items-center gap-3 text-[10px]">
                                <span className="text-kine-sage">EMBY {summary.in_emby}</span>
                                <span className="text-kine-sage-text/80">硬链 {summary.organized}</span>
                                <span className="text-kine-accent">下载中 {summary.downloading}</span>
                                <span className="text-kine-faint">缺失 {summary.missing}</span>
                              </div>
                            </div>
                            <div className="grid grid-cols-6 gap-1.5 sm:grid-cols-10 lg:grid-cols-14">
                              {episodes.map((ep) => {
                                const meta = episodeStatusMeta(ep.status);
                                const isPicked =
                                  selectedEpisode?.season === ep.season &&
                                  selectedEpisode?.episode === ep.episode;
                                return (
                                  <button
                                    key={ep.id}
                                    type="button"
                                    onClick={() =>
                                      setSelectedEpisode((prev) =>
                                        prev?.season === ep.season && prev?.episode === ep.episode
                                          ? null
                                          : { season: ep.season, episode: ep.episode },
                                      )
                                    }
                                    title={`${formatEpisodeCode(ep.season, ep.episode)} · ${meta.label}${ep.air_date ? ` · 播出 ${ep.air_date}` : ""}（点击筛选对应种子）`}
                                    className={`rounded-[2px] border py-1 text-center font-tech text-[10px] transition ${meta.padClass} ${
                                      isPicked
                                        ? "ring-2 ring-kine-accent ring-offset-1 ring-offset-kine-bg"
                                        : "hover:border-kine-accent/70"
                                    }`}
                                  >
                                    E{String(ep.episode).padStart(2, "0")}
                                  </button>
                                );
                              })}
                            </div>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}
                </div>
              )}

              {directKeyword && !selectedItem && (
                <div className="bg-kine-surface px-5 py-3 text-xs text-kine-secondary">
                  直搜关键字：
                  <span className="ml-1 font-tech font-semibold text-kine-ink">
                    {directKeyword}
                  </span>
                </div>
              )}

              {/* Site Errors */}
              {siteErrors.length > 0 && (
                <div className="bg-kine-banner-warn px-5 py-3 text-xs text-kine-accent-text">
                  <div className="flex items-center gap-1.5 font-medium">
                    <AlertTriangle className="h-4 w-4 shrink-0 text-kine-accent" />
                    部分站点查询异常（其余正常站点结果已展示）：
                  </div>
                  <div className="mt-1 flex flex-wrap gap-x-4 gap-y-1 font-tech text-[11px] text-kine-accent-text">
                    {siteErrors.map((se, i) => (
                      <span key={i}>
                        [{se.site_code}] {se.error}
                      </span>
                    ))}
                  </div>
                </div>
              )}

              {/* Scored Results Precision Table */}
              <div>
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-kine-line/10 bg-kine-surface px-5 py-3">
                  <div className="flex flex-wrap items-center gap-3">
                    <span className="font-tech text-[10px] uppercase tracking-[0.2em] text-kine-secondary">
                      多站聚合选种结果
                    </span>
                    {isTvSelection && (
                      <Badge className="bg-kine-accent/14 text-kine-accent-text ring-kine-accent/35 font-tech">
                        {selectedSeason != null
                          ? `S${String(selectedSeason).padStart(2, "0")}`
                          : "全季"}
                      </Badge>
                    )}
                    {selectedEpisode != null && (
                      <button
                        type="button"
                        onClick={() => setSelectedEpisode(null)}
                        title="点击取消单集筛选"
                        className="inline-flex items-center gap-1 rounded-[2px] border border-kine-accent/45 bg-kine-accent/16 px-2 py-0.5 font-tech text-[10px] text-kine-accent-text transition hover:bg-kine-accent/25"
                      >
                        仅 {formatEpisodeCode(selectedEpisode.season, selectedEpisode.episode)}
                        <X className="h-2.5 w-2.5" />
                      </button>
                    )}
                    <span className="font-tech text-xs text-kine-muted">
                      通过 <strong className="text-kine-sage">{passedCount}</strong>
                      {rejectedCount > 0 && (
                        <>
                          {" "}
                          · 淘汰 <strong className="text-kine-crimson-text">{rejectedCount}</strong>
                        </>
                      )}
                      {isTvSelection && rawScoredResults.length !== scopedResults.length && (
                        <span className="ml-1.5 text-kine-faint">
                          （全剧共 {rawScoredResults.length} 条）
                        </span>
                      )}
                    </span>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    {isTvSelection && (
                      <div className="inline-flex rounded border border-kine-line/14 bg-kine-bg p-0.5 text-xs">
                        {(
                          [
                            { id: "all", label: "全部" },
                            { id: "pack", label: "全季包" },
                            { id: "episode", label: "单集" },
                          ] as const
                        ).map((opt) => (
                          <button
                            key={opt.id}
                            type="button"
                            onClick={() => setPackFilter(opt.id)}
                            className={`rounded-[2px] px-2.5 py-0.5 font-medium transition ${
                              packFilter === opt.id
                                ? "bg-kine-accent/18 text-kine-accent-text"
                                : "text-kine-muted hover:text-kine-body"
                            }`}
                          >
                            {opt.label}
                          </button>
                        ))}
                      </div>
                    )}
                    <button
                      type="button"
                      onClick={() => setShowRejected((v) => !v)}
                      className={`inline-flex items-center gap-1.5 rounded border px-2.5 py-1 text-xs transition ${
                        showRejected
                          ? "border-kine-crimson/50 bg-kine-crimson/14 text-kine-crimson-text"
                          : "border-kine-line/14 bg-kine-bg text-kine-secondary hover:border-kine-accent/50 hover:text-kine-ink"
                      }`}
                    >
                      {showRejected ? <Eye className="h-3.5 w-3.5" /> : <EyeOff className="h-3.5 w-3.5" />}
                      {showRejected ? "隐藏已淘汰" : `显示已淘汰 (${rejectedCount})`}
                    </button>
                  </div>
                </div>

                {searchTorrentsMutation.isPending ? (
                  <div className="p-12 text-center font-tech text-xs tracking-wider text-kine-muted">
                    正在跨站限速查询并执行硬过滤与加权打分...
                  </div>
                ) : searchTorrentsMutation.error ? (
                  <div className="p-6 text-sm text-kine-crimson-text">
                    聚合搜种失败：{extractErrorMessage(searchTorrentsMutation.error)}
                  </div>
                ) : (
                  <div className="overflow-x-auto">
                    <table className="w-full text-left text-sm">
                      <thead className="border-b border-kine-line/10 bg-kine-dock font-tech text-[10px] uppercase tracking-wider text-kine-muted">
                        {scoredTable.getHeaderGroups().map((hg) => (
                          <tr key={hg.id}>
                            {hg.headers.map((header) => (
                              <th key={header.id} className="px-4 py-2.5 font-medium">
                                {header.column.getCanSort() ? (
                                  <button
                                    type="button"
                                    onClick={header.column.getToggleSortingHandler()}
                                    className="inline-flex items-center gap-1 hover:text-kine-ink"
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
                      <tbody className="divide-y divide-kine-line/8">
                        {scoredTable.getRowModel().rows.length === 0 ? (
                          <tr>
                            <td colSpan={5} className="px-5 py-12 text-center text-xs text-kine-muted">
                              {scopedResults.length > 0 ? (
                                `当前筛选下全部 ${scopedResults.length} 条种子被硬过滤规则淘汰，可点击右上角「显示已淘汰」查看原因`
                              ) : rawScoredResults.length > 0 && isTvSelection ? (
                                <div className="space-y-2.5">
                                  <div>
                                    当前筛选（
                                    {selectedSeason != null
                                      ? `S${String(selectedSeason).padStart(2, "0")}`
                                      : "全季"}
                                    {packFilter !== "all"
                                      ? ` · ${packFilter === "pack" ? "全季包" : "单集"}`
                                      : ""}
                                    ）暂无匹配种子，全剧共有 {rawScoredResults.length} 条候选
                                  </div>
                                  <button
                                    type="button"
                                    onClick={() => {
                                      setSelectedSeason(null);
                                      setSelectedEpisode(null);
                                      setPackFilter("all");
                                    }}
                                    className="kine-btn-ghost py-1"
                                  >
                                    查看全剧全部候选
                                  </button>
                                </div>
                              ) : (
                                "暂未在已启用站点中找到匹配种子，请确认已配置并启用 PT 站点"
                              )}
                            </td>
                          </tr>
                        ) : (
                          scoredTable.getRowModel().rows.map((row) => {
                            const orig = row.original;
                            const rowKey = `${orig.item.site_id}:${orig.item.site_torrent_id}`;
                            const isExpanded = !!expandedRowIds[rowKey];
                            const isTop = topScoreKey === rowKey;
                            return (
                              <Fragment key={row.id}>
                                <tr
                                  className={`transition ${
                                    !orig.passed
                                      ? "bg-kine-banner-err/70 opacity-65"
                                      : isTop
                                        ? "bg-kine-surface-active"
                                        : "hover:bg-kine-surface-2"
                                  }`}
                                >
                                  {row.getVisibleCells().map((cell) => (
                                    <td key={cell.id} className="px-4 py-3.5 align-top">
                                      {flexRender(cell.column.columnDef.cell, cell.getContext())}
                                    </td>
                                  ))}
                                </tr>
                                {isExpanded && (
                                  <tr className="bg-kine-dock">
                                    <td colSpan={5} className="px-5 py-4">
                                      <div className="space-y-3 text-xs">
                                        {orig.reject_reasons.length > 0 && (
                                          <div className="flex flex-wrap items-center gap-2 text-kine-crimson-text">
                                            <span className="font-medium">硬过滤淘汰：</span>
                                            {orig.reject_reasons.map((r, i) => (
                                              <Badge
                                                key={i}
                                                className="bg-kine-crimson/16 text-kine-crimson-text ring-kine-crimson/35"
                                              >
                                                {r}
                                              </Badge>
                                            ))}
                                          </div>
                                        )}
                                        <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
                                          {orig.breakdown.length === 0 ? (
                                            <span className="text-kine-faint">无加分项</span>
                                          ) : (
                                            orig.breakdown.map((f, i) => (
                                              <div key={i} className="space-y-1">
                                                <div className="flex items-center justify-between font-tech text-[11px]">
                                                  <span className="truncate text-kine-secondary">
                                                    {dimensionLabel(f.dimension)} ·{" "}
                                                    <span className="text-kine-body">{f.label}</span>
                                                  </span>
                                                  <span
                                                    className={`ml-2 shrink-0 ${
                                                      f.points >= 0
                                                        ? "text-kine-accent"
                                                        : "text-kine-crimson-text"
                                                    }`}
                                                  >
                                                    {f.points >= 0
                                                      ? `+${f.points.toFixed(1)}`
                                                      : f.points.toFixed(1)}
                                                  </span>
                                                </div>
                                                <div className="h-1 w-full bg-kine-track">
                                                  <div
                                                    className={`h-full ${
                                                      f.points >= 0
                                                        ? "bg-kine-accent/85"
                                                        : "bg-kine-crimson"
                                                    }`}
                                                    style={{
                                                      width: `${Math.min(100, (Math.abs(f.points) / 40) * 100)}%`,
                                                    }}
                                                  />
                                                </div>
                                              </div>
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
          ) : !submittedQuery ? (
            /* Default Home: Unified Watchlist & Per-Season Matrix */
            <WatchlistSection
              subscriptions={subscriptions}
              isLoading={subsLoading}
              error={subsError}
              profiles={profiles}
              onOpenDetail={(sub, seasonNum) => {
                const mt: MediaType = sub.media_type === "tv" ? "tv" : "movie";
                const resolvedSeason =
                  seasonNum !== undefined ? seasonNum : (sub.season_number ?? 0);
                const nextSeason = mt === "tv" ? (resolvedSeason > 0 ? resolvedSeason : null) : null;
                preferredSeasonRef.current = { tmdbId: sub.tmdb_id, season: nextSeason };
                setActionBanner(null);
                setExpandedRowIds({});
                setSelectedEpisode(null);
                setPackFilter("all");
                setSelectedSeason(nextSeason);
                setSelectedItem({
                  tmdb_id: sub.tmdb_id,
                  media_type: mt,
                  title: sub.title,
                  original_title: sub.original_title,
                  year: sub.year,
                  overview: "",
                  poster_path: sub.poster_path,
                  vote_average: 0,
                });
              }}
            />
          ) : (
            /* TMDB Framed Poster Grid */
            <div>
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-kine-line/10 bg-kine-surface px-5 py-3">
                <div className="flex items-center gap-2.5 text-xs text-kine-secondary">
                  <span className="font-tech text-[10px] uppercase tracking-[0.2em] text-kine-muted">
                    TMDB 检索
                  </span>
                  <span className="font-medium text-kine-ink">「{submittedQuery}」</span>
                  {tmdbSearchQuery.data && (
                    <span className="font-tech text-[11px] text-kine-faint">
                      共 {tmdbSearchQuery.data.length} 条
                    </span>
                  )}
                </div>
                <button
                  type="button"
                  onClick={() => {
                    setQueryInput("");
                    setSubmittedQuery("");
                    void navigate({ to: "/discover", search: {}, replace: true });
                  }}
                  className="kine-btn-ghost py-1 text-xs"
                >
                  <ArrowLeft className="h-3.5 w-3.5" />
                  返回我的片单
                </button>
              </div>

              <div className="p-5">
                {tmdbSearchQuery.isFetching ? (
                  <div className="py-16 text-center font-tech text-xs tracking-wider text-kine-muted">
                    SEARCHING TMDB CATALOG...
                  </div>
                ) : tmdbSearchQuery.error ? (
                  <div className="rounded border border-kine-crimson/40 bg-kine-crimson/12 p-4 text-xs text-kine-crimson-text">
                    TMDB 搜索失败：{extractErrorMessage(tmdbSearchQuery.error)}
                    （请确认已在系统设置中填写 TMDB API Key，或使用「直搜 PT 站」）
                  </div>
                ) : (tmdbSearchQuery.data?.length ?? 0) === 0 ? (
                  <div className="py-16 text-center text-xs text-kine-muted">
                    未在 TMDB 中找到与「{submittedQuery}」匹配的影片
                  </div>
                ) : (
                  <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5">
                    {tmdbSearchQuery.data!.map((item) => {
                      const isSubbed = subscribedKeySet.has(`${item.media_type}:${item.tmdb_id}`);
                      return (
                        <button
                          key={`${item.media_type}-${item.tmdb_id}`}
                          type="button"
                          onClick={() => {
                            preferredSeasonRef.current = null;
                            setActionBanner(null);
                            setExpandedRowIds({});
                            setSelectedEpisode(null);
                            setSelectedItem(item);
                          }}
                          className="group flex flex-col overflow-hidden rounded border border-kine-line/12 bg-kine-surface text-left transition hover:-translate-y-0.5 hover:border-kine-accent/60"
                        >
                          <div className="relative aspect-[2/3] w-full overflow-hidden bg-kine-bg p-1">
                            <MediaPoster
                              title={item.title}
                              originalTitle={item.original_title}
                              year={item.year}
                              mediaType={item.media_type}
                              posterPath={item.poster_path}
                              size="w342"
                              className="h-full w-full transition duration-300 group-hover:scale-[1.03]"
                            />
                            <div className="absolute left-2.5 top-2.5 flex items-center gap-1">
                              <Badge className="bg-[#0D0C0A]/82 text-[#FAF4E8] ring-[#F4ECDE]/25 font-tech backdrop-blur-sm">
                                {item.media_type === "tv" ? "TV" : "FILM"}
                              </Badge>
                              {isSubbed && (
                                <Badge className="bg-[#121C15]/88 text-[#9FD3AD] ring-[#8CC29B]/40 font-tech backdrop-blur-sm">
                                  追新中
                                </Badge>
                              )}
                            </div>
                            {item.vote_average > 0 && (
                              <div className="absolute right-2.5 top-2.5 inline-flex items-center gap-0.5 rounded-[2px] bg-[#0D0C0A]/82 px-1.5 py-0.5 font-tech text-[10px] font-medium text-[#F6D48A] ring-1 ring-[#E0AC48]/40 backdrop-blur-sm">
                                <Star className="h-2.5 w-2.5 fill-[#E0AC48] text-[#E0AC48]" />
                                {item.vote_average.toFixed(1)}
                              </div>
                            )}
                          </div>
                          <div className="flex flex-1 flex-col p-3">
                            <div className="font-editorial line-clamp-1 text-sm font-medium text-kine-ink group-hover:text-kine-accent-text">
                              {item.title}
                            </div>
                            <div className="mt-0.5 flex items-center justify-between gap-1 font-tech text-[10px] text-kine-muted">
                              <span className="truncate">{item.original_title || "—"}</span>
                              <span className="shrink-0">{item.year ?? ""}</span>
                            </div>
                            {item.overview && (
                              <p className="mt-2 line-clamp-2 text-[11px] leading-relaxed text-kine-faint">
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
            </div>
          )}
        </div>
      )}

      {/* TAB 2: LOCAL RSS FTS5 FAST SEARCH */}
      {activeTab === "rss" && (
        <div className="divide-y divide-kine-line/10">
          <form
            className="flex flex-wrap items-center gap-2.5 bg-kine-dock px-5 py-3.5"
            onSubmit={(e) => {
              e.preventDefault();
              setRssQuery(rssInput.trim());
            }}
          >
            <div className="relative min-w-[240px] flex-1">
              <Search className="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-kine-muted" />
              <input
                type="text"
                value={rssInput}
                onChange={(e) => setRssInput(e.target.value)}
                placeholder="零风控查询本地 SQLite FTS5 RSS 缓存（留空显示最新入库 50 条）..."
                className="kine-input h-9 pl-9"
              />
            </div>
            <button type="submit" className="kine-btn-primary h-9 px-4">
              <Rss className="h-3.5 w-3.5" />
              检索本地 RSS
            </button>
          </form>

          <div>
            <div className="flex items-center justify-between border-b border-kine-line/10 bg-kine-surface px-5 py-3">
              <span className="font-tech text-[10px] uppercase tracking-[0.2em] text-kine-secondary">
                本地 RSS 增量缓存{rssQuery ? ` · 关键词「${rssQuery}」` : " · 最新抓取"}
              </span>
              <span className="font-tech text-[11px] text-kine-faint">
                共 {rssSearchQuery.data?.length ?? 0} 条
              </span>
            </div>

            {rssSearchQuery.isLoading ? (
              <div className="p-10 text-center font-tech text-xs text-kine-muted">
                正在查询本地 RSS 缓存...
              </div>
            ) : rssSearchQuery.error ? (
              <div className="p-6 text-xs text-kine-crimson-text">
                RSS 检索失败：{extractErrorMessage(rssSearchQuery.error)}
              </div>
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full text-left text-sm">
                  <thead className="border-b border-kine-line/10 bg-kine-dock font-tech text-[10px] uppercase tracking-wider text-kine-muted">
                    {rssTable.getHeaderGroups().map((hg) => (
                      <tr key={hg.id}>
                        {hg.headers.map((header) => (
                          <th key={header.id} className="px-4 py-2.5 font-medium">
                            {flexRender(header.column.columnDef.header, header.getContext())}
                          </th>
                        ))}
                      </tr>
                    ))}
                  </thead>
                  <tbody className="divide-y divide-kine-line/8">
                    {rssTable.getRowModel().rows.length === 0 ? (
                      <tr>
                        <td colSpan={5} className="px-5 py-12 text-center text-xs text-kine-muted">
                          本地 RSS 缓存中暂无匹配记录
                        </td>
                      </tr>
                    ) : (
                      rssTable.getRowModel().rows.map((row) => (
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
        </div>
      )}
    </div>
  );
}
