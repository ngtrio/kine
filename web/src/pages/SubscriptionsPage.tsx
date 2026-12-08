import { useMemo, useState } from "react";
import { Link, useNavigate } from "@tanstack/react-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  BookmarkMinus,
  Compass,
  Pause,
  Play,
  Radio,
  RefreshCw,
  Search,
} from "lucide-react";
import {
  api,
  type MediaType,
  type SubscriptionEpisode,
  type SubscriptionSyncResult,
  type SubscriptionWithEpisodes,
} from "../api/client";
import { Badge } from "../components/Badge";
import { ConfirmModal } from "../components/ConfirmModal";
import { MediaPoster } from "../components/MediaPoster";
import {
  episodeStatusMeta,
  extractErrorMessage,
  formatEpisodeCode,
  subscriptionStatusMeta,
} from "../lib/format";

type StatusFilter = "all" | "active" | "paused" | "completed";

export function SubscriptionsPage() {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [filter, setFilter] = useState<StatusFilter>("all");
  const [syncingId, setSyncingId] = useState<number | null>(null);
  const [syncFeedback, setSyncFeedback] = useState<
    Record<number, { ok: boolean; text: string }>
  >({});
  const [banner, setBanner] = useState<{ ok: boolean; text: string } | null>(null);
  const [deletingSub, setDeletingSub] = useState<SubscriptionWithEpisodes | null>(null);

  const { data: subscriptions = [], isLoading, error } = useQuery({
    queryKey: ["subscriptions"],
    queryFn: api.listSubscriptions,
    refetchInterval: 30_000,
  });

  const { data: profiles = [] } = useQuery({
    queryKey: ["scoring-profiles"],
    queryFn: api.listScoringProfiles,
  });

  const syncMutation = useMutation({
    mutationFn: async (id: number) => {
      setSyncingId(id);
      const res: SubscriptionSyncResult = await api.syncSubscription(id);
      return { id, res };
    },
    onSuccess: async ({ id, res }) => {
      setSyncFeedback((prev) => ({
        ...prev,
        [id]: {
          ok: true,
          text: `${res.message}（命中 ${res.matched} · 推送 ${res.pushed}）`,
        },
      }));
      await queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
      await queryClient.invalidateQueries({ queryKey: ["downloads"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err, id) => {
      setSyncFeedback((prev) => ({
        ...prev,
        [id]: { ok: false, text: extractErrorMessage(err, "巡检失败") },
      }));
    },
    onSettled: () => setSyncingId(null),
  });

  const updateMutation = useMutation({
    mutationFn: ({
      id,
      patch,
    }: {
      id: number;
      patch: {
        status?: "active" | "paused" | "completed";
        scoring_profile_id?: number | null;
        season_number?: number | null;
      };
    }) => api.updateSubscription(id, patch),
    onSuccess: async () => {
      setBanner(null);
      await queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => setBanner({ ok: false, text: extractErrorMessage(err, "更新订阅失败") }),
  });

  const deleteMutation = useMutation({
    mutationFn: (id: number) => api.deleteSubscription(id),
    onSuccess: async () => {
      setDeletingSub(null);
      setBanner({ ok: true, text: "已取消订阅" });
      await queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => {
      setDeletingSub(null);
      setBanner({ ok: false, text: extractErrorMessage(err, "取消订阅失败") });
    },
  });

  const counts = useMemo(() => {
    const c = { all: subscriptions.length, active: 0, paused: 0, completed: 0 };
    for (const s of subscriptions) {
      if (s.status === "active") c.active += 1;
      else if (s.status === "paused") c.paused += 1;
      else if (s.status === "completed") c.completed += 1;
    }
    return c;
  }, [subscriptions]);

  const filtered = useMemo(() => {
    if (filter === "all") return subscriptions;
    return subscriptions.filter((s) => s.status === filter);
  }, [subscriptions, filter]);

  const tabs: { key: StatusFilter; label: string; count: number }[] = [
    { key: "all", label: "全部订阅", count: counts.all },
    { key: "active", label: "追更中", count: counts.active },
    { key: "paused", label: "已暂停", count: counts.paused },
    { key: "completed", label: "已完成", count: counts.completed },
  ];

  return (
    <div className="divide-y divide-kine-line/10">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3 bg-kine-surface px-5 py-4">
        <div>
          <div className="font-tech text-[10px] uppercase tracking-[0.22em] text-kine-accent">
            03 // SUBSCRIPTION &amp; EPISODE MATRIX
          </div>
          <h2 className="mt-0.5 font-editorial text-xl text-kine-ink">电影与剧集订阅追踪</h2>
        </div>
        <Link to="/discover" className="kine-btn-primary py-2">
          <Compass className="h-3.5 w-3.5" />
          前往发现页添加订阅
        </Link>
      </div>

      {/* Filter Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3 bg-kine-dock px-5 py-2.5">
        <div className="flex flex-wrap items-center gap-1.5">
          {tabs.map((t) => (
            <button
              key={t.key}
              type="button"
              onClick={() => setFilter(t.key)}
              className={`inline-flex items-center gap-1.5 rounded px-3 py-1.5 text-xs font-medium transition ${
                filter === t.key
                  ? "bg-kine-accent/14 text-kine-accent-text ring-1 ring-kine-accent/35"
                  : "text-kine-muted hover:bg-kine-surface-active hover:text-kine-body"
              }`}
            >
              {t.label}
              <span className="rounded-[2px] bg-kine-bg px-1.5 py-0.5 font-tech text-[10px] text-kine-muted">
                {t.count}
              </span>
            </button>
          ))}
        </div>

        <div className="hidden items-center gap-3 font-tech text-[10px] text-kine-muted sm:flex">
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

      {banner && (
        <div
          className={`flex items-center justify-between px-5 py-2.5 text-xs ${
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

      {isLoading ? (
        <div className="p-10 font-tech text-xs tracking-wider text-kine-muted">
          LOADING SUBSCRIPTIONS...
        </div>
      ) : error ? (
        <div className="m-5 rounded border border-kine-crimson/40 bg-kine-crimson/12 p-4 text-xs text-kine-crimson-text">
          加载订阅失败：{extractErrorMessage(error)}
        </div>
      ) : filtered.length === 0 ? (
        <div className="m-5 border border-kine-line/10 bg-kine-surface px-6 py-16 text-center">
          <Radio className="mx-auto h-8 w-8 text-kine-accent/60" />
          <p className="mt-3 font-editorial text-lg text-kine-ink">
            {filter === "all" ? "暂无订阅记录" : "当前筛选条件下暂无订阅"}
          </p>
          <p className="mt-1.5 text-xs text-kine-muted">
            在「发现与选种」页搜索 TMDB 电影或连载剧集，一键加入自动追更
          </p>
          <Link to="/discover" className="kine-btn-primary mt-5 inline-flex py-2">
            <Compass className="h-3.5 w-3.5" /> 去发现影片
          </Link>
        </div>
      ) : (
        <div className="divide-y divide-kine-line/10">
          {filtered.map((sub) => (
            <SubscriptionRow
              key={sub.id}
              sub={sub}
              profiles={profiles}
              syncing={syncingId === sub.id}
              feedback={syncFeedback[sub.id]}
              onInspect={(seasonNum) => {
                const mt: MediaType = sub.media_type === "tv" ? "tv" : "movie";
                const resolvedSeason =
                  seasonNum !== undefined ? seasonNum : (sub.season_number ?? 0);
                void navigate({
                  to: "/discover",
                  search: {
                    tab: "tmdb",
                    tmdbId: sub.tmdb_id,
                    mediaType: mt,
                    ...(mt === "tv" ? { season: resolvedSeason } : {}),
                  },
                });
              }}
              onSync={() => syncMutation.mutate(sub.id)}
              onTogglePause={() =>
                updateMutation.mutate({
                  id: sub.id,
                  patch: { status: sub.status === "paused" ? "active" : "paused" },
                })
              }
              onChangeProfile={(profileId) =>
                updateMutation.mutate({
                  id: sub.id,
                  patch: { scoring_profile_id: profileId },
                })
              }
              onChangeSeason={(seasonNumber) =>
                updateMutation.mutate({
                  id: sub.id,
                  patch: { season_number: seasonNumber },
                })
              }
              onDelete={() => setDeletingSub(sub)}
            />
          ))}
        </div>
      )}

      <ConfirmModal
        open={deletingSub !== null}
        onClose={() => setDeletingSub(null)}
        onConfirm={() => {
          if (deletingSub) deleteMutation.mutate(deletingSub.id);
        }}
        title="取消追更订阅"
        description={
          deletingSub
            ? `确定取消订阅「${deletingSub.title}${
                deletingSub.media_type === "tv"
                  ? deletingSub.season_number != null
                    ? ` · S${String(deletingSub.season_number).padStart(2, "0")}`
                    : " · 全季"
                  : ""
              }」？已下载和已入库的媒体文件不受影响。`
            : ""
        }
        confirmLabel="确认取消订阅"
        pendingLabel="取消中..."
        pending={deleteMutation.isPending}
      />
    </div>
  );
}

interface SubscriptionRowProps {
  sub: SubscriptionWithEpisodes;
  profiles: { id: number; name: string }[];
  syncing: boolean;
  feedback?: { ok: boolean; text: string };
  onInspect: (seasonNum?: number) => void;
  onSync: () => void;
  onTogglePause: () => void;
  onChangeProfile: (profileId: number | null) => void;
  onChangeSeason: (seasonNumber: number | null) => void;
  onDelete: () => void;
}

function summarizeEpisodes(episodes: SubscriptionEpisode[]) {
  const stats = {
    total: episodes.length,
    in_emby: 0,
    organized: 0,
    downloading: 0,
    missing: 0,
  };
  for (const ep of episodes) {
    if (ep.status === "in_emby") stats.in_emby += 1;
    else if (ep.status === "organized") stats.organized += 1;
    else if (ep.status === "downloading") stats.downloading += 1;
    else stats.missing += 1;
  }
  const done = stats.in_emby + stats.organized;
  const pct = stats.total > 0 ? Math.round((done / stats.total) * 100) : 0;
  return { ...stats, done, pct };
}

function SubscriptionRow({
  sub,
  profiles,
  syncing,
  feedback,
  onInspect,
  onSync,
  onTogglePause,
  onChangeProfile,
  onChangeSeason,
  onDelete,
}: SubscriptionRowProps) {
  const statusInfo = subscriptionStatusMeta(sub.status);

  const epSummary = useMemo(() => summarizeEpisodes(sub.episodes), [sub.episodes]);

  const seasonGroups = useMemo(() => {
    const map = new Map<number, SubscriptionEpisode[]>();
    for (const ep of sub.episodes) {
      const list = map.get(ep.season);
      if (list) list.push(ep);
      else map.set(ep.season, [ep]);
    }
    return Array.from(map.entries())
      .sort(([a], [b]) => a - b)
      .map(([season, episodes]) => ({
        season,
        episodes,
        summary: summarizeEpisodes(episodes),
      }));
  }, [sub.episodes]);

  const seasonOptions = useMemo(() => {
    const set = new Set<number>();
    if (sub.season_number != null && sub.season_number > 0) set.add(sub.season_number);
    for (const g of seasonGroups) {
      if (g.season > 0) set.add(g.season);
    }
    return Array.from(set).sort((a, b) => a - b);
  }, [sub.season_number, seasonGroups]);

  return (
    <div className="bg-kine-surface/70 px-5 py-5 transition hover:bg-kine-surface-2">
      <div className="flex flex-col gap-5 md:flex-row">
        {/* Framed Poster */}
        <button
          type="button"
          onClick={() => onInspect()}
          title="查看该片多站选种结果"
          className="h-34 w-23 shrink-0 overflow-hidden rounded-[2px] border border-kine-line/15 bg-kine-bg p-0.5 transition hover:border-kine-accent/60"
        >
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
        </button>

        {/* Body */}
        <div className="min-w-0 flex-1 space-y-3.5">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="min-w-0 space-y-1">
              <div className="flex flex-wrap items-baseline gap-2.5">
                <button
                  type="button"
                  onClick={() => onInspect()}
                  className="font-editorial truncate text-xl text-kine-ink transition hover:text-kine-accent-text"
                >
                  {sub.title}
                </button>
                {sub.year && (
                  <span className="font-tech text-xs text-kine-muted">({sub.year})</span>
                )}
                <Badge className={statusInfo.className}>{statusInfo.label}</Badge>
                <Badge className="bg-kine-surface-2 text-kine-secondary ring-kine-line/14 font-tech">
                  {sub.media_type === "tv"
                    ? sub.season_number != null
                      ? `S${String(sub.season_number).padStart(2, "0")}`
                      : "整剧 · 全季"
                    : "FILM"}
                </Badge>
              </div>
              <div className="flex flex-wrap items-center gap-2.5 font-tech text-[11px] text-kine-muted">
                {sub.original_title && sub.original_title !== sub.title && (
                  <span className="font-editorial italic text-xs text-kine-secondary">
                    {sub.original_title}
                  </span>
                )}
                <span>TMDB #{sub.tmdb_id}</span>
                {sub.imdb_id && <span className="text-kine-accent/90">{sub.imdb_id}</span>}
              </div>
            </div>

            {/* Controls */}
            <div className="flex flex-wrap items-center gap-2">
              {sub.media_type === "tv" && seasonOptions.length > 0 && (
                <select
                  value={sub.season_number ?? ""}
                  onChange={(e) =>
                    onChangeSeason(e.target.value ? Number(e.target.value) : null)
                  }
                  title="切换追更季范围"
                  className="kine-select"
                >
                  <option value="">整剧（全季）</option>
                  {seasonOptions.map((s) => (
                    <option key={s} value={s}>
                      仅第 {s} 季 (S{String(s).padStart(2, "0")})
                    </option>
                  ))}
                </select>
              )}

              <select
                value={sub.scoring_profile_id ?? ""}
                onChange={(e) =>
                  onChangeProfile(e.target.value ? Number(e.target.value) : null)
                }
                title="选种打分档位"
                className="kine-select"
              >
                <option value="">默认打分档位</option>
                {profiles.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>

              <button
                type="button"
                onClick={() => onInspect()}
                title="进入多站选种打分"
                className="kine-btn-ghost py-1.5"
              >
                <Search className="h-3.5 w-3.5" />
                选种
              </button>

              <button
                type="button"
                disabled={syncing}
                onClick={onSync}
                className="kine-btn-primary py-1.5"
              >
                <RefreshCw className={`h-3.5 w-3.5 ${syncing ? "animate-spin" : ""}`} />
                {syncing ? "巡检中..." : "立即巡检"}
              </button>

              {sub.status !== "completed" && (
                <button
                  type="button"
                  onClick={onTogglePause}
                  className="kine-btn-ghost py-1.5"
                >
                  {sub.status === "paused" ? (
                    <>
                      <Play className="h-3.5 w-3.5 text-kine-sage" /> 恢复
                    </>
                  ) : (
                    <>
                      <Pause className="h-3.5 w-3.5 text-kine-accent" /> 暂停
                    </>
                  )}
                </button>
              )}

              <button
                type="button"
                onClick={onDelete}
                title="取消订阅"
                className="kine-btn-ghost py-1.5 text-kine-muted hover:border-kine-crimson/60 hover:text-kine-crimson-text"
              >
                <BookmarkMinus className="h-3.5 w-3.5" />
                取消订阅
              </button>
            </div>
          </div>

          {feedback && (
            <div
              className={`rounded border px-3 py-1.5 text-xs ${
                feedback.ok
                  ? "border-kine-sage/35 bg-kine-sage/10 text-kine-sage-text"
                  : "border-kine-crimson/40 bg-kine-crimson/12 text-kine-crimson-text"
              }`}
            >
              {feedback.text}
            </div>
          )}

          {/* Per-Season Tactile Hardware Step-Sequencer Episode Matrix */}
          {seasonGroups.length > 0 && (
            <div className="space-y-3 rounded border border-kine-line/10 bg-kine-bg p-3.5">
              {seasonGroups.length > 1 && (
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-kine-line/10 pb-2.5 font-tech text-[11px]">
                  <span className="text-kine-body">
                    全剧总进度 {epSummary.done} / {epSummary.total}{" "}
                    <span className="text-kine-accent">({epSummary.pct}%)</span>
                    <span className="ml-2 text-[10px] text-kine-muted">
                      共 {seasonGroups.length} 季
                    </span>
                  </span>
                  <div className="flex flex-wrap items-center gap-3 text-[10px]">
                    <span className="text-kine-sage">EMBY {epSummary.in_emby}</span>
                    <span className="text-kine-sage-text/80">硬链 {epSummary.organized}</span>
                    <span className="text-kine-accent">下载中 {epSummary.downloading}</span>
                    <span className="text-kine-faint">缺失 {epSummary.missing}</span>
                  </div>
                </div>
              )}

              <div className="divide-y divide-kine-line/8">
                {seasonGroups.map(({ season, episodes, summary }) => (
                  <div key={season} className="space-y-2 py-2.5 first:pt-0 last:pb-0">
                    <div className="flex flex-wrap items-center justify-between gap-2 font-tech text-[11px]">
                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          onClick={() => onInspect(season)}
                          title={`前往选种第 ${season} 季`}
                          className="rounded-[2px] border border-kine-line/18 bg-kine-surface px-1.5 py-0.5 text-[10px] font-semibold text-kine-accent-text transition hover:border-kine-accent/60"
                        >
                          S{String(season).padStart(2, "0")}
                        </button>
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

                    <div className="h-1 w-full overflow-hidden bg-kine-track">
                      <div
                        className="h-full bg-gradient-to-r from-kine-accent to-kine-sage transition-all"
                        style={{ width: `${summary.pct}%` }}
                      />
                    </div>

                    <div className="grid grid-cols-6 gap-1.5 pt-0.5 sm:grid-cols-10 lg:grid-cols-12">
                      {episodes.map((ep) => {
                        const meta = episodeStatusMeta(ep.status);
                        return (
                          <span
                            key={ep.id}
                            title={`${formatEpisodeCode(ep.season, ep.episode)} · ${meta.label}${ep.air_date ? ` · 播出 ${ep.air_date}` : ""}`}
                            className={`rounded-[2px] border py-1 text-center font-tech text-[10px] ${meta.padClass}`}
                          >
                            E{String(ep.episode).padStart(2, "0")}
                          </span>
                        );
                      })}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
