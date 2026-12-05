import { useMemo, useState } from "react";
import { Link } from "@tanstack/react-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Compass,
  Film,
  Pause,
  Play,
  Radio,
  RefreshCw,
  Trash2,
  Tv,
} from "lucide-react";
import {
  api,
  type SubscriptionSyncResult,
  type SubscriptionWithEpisodes,
} from "../api/client";
import { Badge } from "../components/Badge";
import {
  episodeStatusMeta,
  extractErrorMessage,
  formatEpisodeCode,
  subscriptionStatusMeta,
  tmdbPosterUrl,
} from "../lib/format";

type StatusFilter = "all" | "active" | "paused" | "completed";

export function SubscriptionsPage() {
  const queryClient = useQueryClient();
  const [filter, setFilter] = useState<StatusFilter>("all");
  const [syncingId, setSyncingId] = useState<number | null>(null);
  const [syncFeedback, setSyncFeedback] = useState<
    Record<number, { ok: boolean; text: string }>
  >({});
  const [banner, setBanner] = useState<{ ok: boolean; text: string } | null>(null);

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
      patch: { status?: "active" | "paused" | "completed"; scoring_profile_id?: number | null };
    }) => api.updateSubscription(id, patch),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => setBanner({ ok: false, text: extractErrorMessage(err, "更新订阅失败") }),
  });

  const deleteMutation = useMutation({
    mutationFn: (id: number) => api.deleteSubscription(id),
    onSuccess: async () => {
      setBanner({ ok: true, text: "已移除订阅" });
      await queryClient.invalidateQueries({ queryKey: ["subscriptions"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => setBanner({ ok: false, text: extractErrorMessage(err, "删除订阅失败") }),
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
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-semibold text-white">电影与剧集订阅追踪</h2>
          <p className="text-xs text-slate-400">
            Emby 查库防重 · 逐集状态追踪 · 本地 RSS 缓存优先匹配后按打分档位自动推送
          </p>
        </div>
        <Link
          to="/discover"
          className="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3.5 py-2 text-xs font-medium text-white transition hover:bg-indigo-500"
        >
          <Compass className="h-4 w-4" />
          前往发现页添加订阅
        </Link>
      </div>

      {/* Filter Tabs */}
      <div className="flex flex-wrap items-center gap-2 border-b border-slate-800 pb-3">
        {tabs.map((t) => (
          <button
            key={t.key}
            type="button"
            onClick={() => setFilter(t.key)}
            className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition ${
              filter === t.key
                ? "bg-indigo-500/15 text-indigo-300 ring-1 ring-indigo-500/35"
                : "text-slate-400 hover:bg-slate-800/70 hover:text-slate-200"
            }`}
          >
            {t.label}
            <span className="rounded-full bg-slate-950/70 px-1.5 py-0.5 font-mono text-[10px] text-slate-400">
              {t.count}
            </span>
          </button>
        ))}
      </div>

      {banner && (
        <div
          className={`flex items-center justify-between rounded-lg border px-4 py-2.5 text-xs ${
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

      {isLoading ? (
        <div className="text-sm text-slate-400">正在加载订阅列表...</div>
      ) : error ? (
        <div className="rounded-xl border border-rose-500/30 bg-rose-500/10 p-4 text-sm text-rose-300">
          加载订阅失败：{extractErrorMessage(error)}
        </div>
      ) : filtered.length === 0 ? (
        <div className="rounded-xl border border-slate-800 bg-slate-900/70 p-12 text-center">
          <Radio className="mx-auto h-8 w-8 text-slate-600" />
          <p className="mt-3 text-sm text-slate-300">
            {filter === "all" ? "暂无订阅记录" : "当前筛选条件下暂无订阅"}
          </p>
          <p className="mt-1 text-xs text-slate-500">
            在「发现与选种」页搜索 TMDB 电影或连载剧集，一键加入自动追更
          </p>
          <Link
            to="/discover"
            className="mt-4 inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white hover:bg-indigo-500"
          >
            <Compass className="h-3.5 w-3.5" /> 去发现影片
          </Link>
        </div>
      ) : (
        <div className="space-y-4">
          {filtered.map((sub) => (
            <SubscriptionCard
              key={sub.id}
              sub={sub}
              profiles={profiles}
              syncing={syncingId === sub.id}
              feedback={syncFeedback[sub.id]}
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
              onDelete={() => {
                if (window.confirm(`确定删除订阅「${sub.title}」？`)) {
                  deleteMutation.mutate(sub.id);
                }
              }}
            />
          ))}
        </div>
      )}
    </div>
  );
}

interface SubscriptionCardProps {
  sub: SubscriptionWithEpisodes;
  profiles: { id: number; name: string }[];
  syncing: boolean;
  feedback?: { ok: boolean; text: string };
  onSync: () => void;
  onTogglePause: () => void;
  onChangeProfile: (profileId: number | null) => void;
  onDelete: () => void;
}

function SubscriptionCard({
  sub,
  profiles,
  syncing,
  feedback,
  onSync,
  onTogglePause,
  onChangeProfile,
  onDelete,
}: SubscriptionCardProps) {
  const poster = tmdbPosterUrl(sub.poster_path, "w185");
  const statusInfo = subscriptionStatusMeta(sub.status);

  const epSummary = useMemo(() => {
    const stats = { total: sub.episodes.length, in_emby: 0, organized: 0, downloading: 0, missing: 0 };
    for (const ep of sub.episodes) {
      if (ep.status === "in_emby") stats.in_emby += 1;
      else if (ep.status === "organized") stats.organized += 1;
      else if (ep.status === "downloading") stats.downloading += 1;
      else stats.missing += 1;
    }
    const done = stats.in_emby + stats.organized;
    const pct = stats.total > 0 ? Math.round((done / stats.total) * 100) : 0;
    return { ...stats, done, pct };
  }, [sub.episodes]);

  return (
    <div className="rounded-xl border border-slate-800 bg-slate-900/75 p-4 transition hover:border-slate-700">
      <div className="flex flex-col gap-4 md:flex-row">
        {/* Poster */}
        <div className="h-32 w-22 shrink-0 overflow-hidden rounded-lg border border-slate-800 bg-slate-950">
          {poster ? (
            <img
              src={poster}
              alt={sub.title}
              className="h-full w-full object-cover"
              loading="lazy"
            />
          ) : (
            <div className="flex h-full w-full items-center justify-center text-slate-600">
              {sub.media_type === "tv" ? <Tv className="h-7 w-7" /> : <Film className="h-7 w-7" />}
            </div>
          )}
        </div>

        {/* Body */}
        <div className="min-w-0 flex-1 space-y-3">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="truncate text-base font-semibold text-white">{sub.title}</h3>
                {sub.year && <span className="font-mono text-xs text-slate-400">({sub.year})</span>}
                <Badge className={statusInfo.className}>{statusInfo.label}</Badge>
                <Badge className="bg-slate-800 text-slate-300 ring-slate-700">
                  {sub.media_type === "tv"
                    ? sub.season_number != null
                      ? `剧集 · 第 ${sub.season_number} 季`
                      : "剧集 · 全季"
                    : "电影"}
                </Badge>
              </div>
              <div className="mt-1 flex flex-wrap items-center gap-2 text-xs text-slate-400">
                {sub.original_title && sub.original_title !== sub.title && (
                  <span className="truncate">{sub.original_title}</span>
                )}
                <span className="font-mono text-[11px] text-slate-500">
                  TMDB #{sub.tmdb_id}
                </span>
                {sub.imdb_id && (
                  <span className="font-mono text-[11px] text-amber-300/80">{sub.imdb_id}</span>
                )}
              </div>
            </div>

            {/* Controls */}
            <div className="flex flex-wrap items-center gap-2">
              <select
                value={sub.scoring_profile_id ?? ""}
                onChange={(e) =>
                  onChangeProfile(e.target.value ? Number(e.target.value) : null)
                }
                title="选种打分档位"
                className="rounded-lg border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs text-slate-200 focus:border-indigo-500 focus:outline-none"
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
                disabled={syncing}
                onClick={onSync}
                className="inline-flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3 py-1.5 text-xs font-medium text-white transition hover:bg-indigo-500 disabled:opacity-50"
              >
                <RefreshCw className={`h-3.5 w-3.5 ${syncing ? "animate-spin" : ""}`} />
                {syncing ? "巡检中..." : "立即巡检"}
              </button>

              {sub.status !== "completed" && (
                <button
                  type="button"
                  onClick={onTogglePause}
                  className="inline-flex items-center gap-1 rounded-lg border border-slate-700 bg-slate-950/70 px-2.5 py-1.5 text-xs text-slate-200 transition hover:border-amber-500 hover:text-amber-300"
                >
                  {sub.status === "paused" ? (
                    <>
                      <Play className="h-3.5 w-3.5" /> 恢复
                    </>
                  ) : (
                    <>
                      <Pause className="h-3.5 w-3.5" /> 暂停
                    </>
                  )}
                </button>
              )}

              <button
                type="button"
                onClick={onDelete}
                title="删除订阅"
                className="rounded-lg border border-slate-700 p-1.5 text-slate-400 transition hover:border-rose-500 hover:text-rose-300"
              >
                <Trash2 className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>

          {feedback && (
            <div
              className={`rounded-lg border px-3 py-1.5 text-xs ${
                feedback.ok
                  ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-300"
                  : "border-rose-500/30 bg-rose-500/10 text-rose-300"
              }`}
            >
              {feedback.text}
            </div>
          )}

          {/* TV Episodes Tracker */}
          {sub.episodes.length > 0 && (
            <div className="space-y-2 rounded-lg border border-slate-800/90 bg-slate-950/50 p-3">
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <div className="flex flex-wrap items-center gap-3 text-slate-400">
                  <span className="font-medium text-slate-200">
                    进度 {epSummary.done} / {epSummary.total} ({epSummary.pct}%)
                  </span>
                  <span className="text-emerald-400">Emby 已有 {epSummary.in_emby}</span>
                  <span className="text-teal-400">已整理 {epSummary.organized}</span>
                  <span className="text-indigo-400">下载中 {epSummary.downloading}</span>
                  <span className="text-slate-500">缺失 {epSummary.missing}</span>
                </div>
              </div>

              <div className="h-1.5 w-full overflow-hidden rounded-full bg-slate-800">
                <div
                  className="h-full rounded-full bg-gradient-to-r from-indigo-500 to-emerald-500 transition-all"
                  style={{ width: `${epSummary.pct}%` }}
                />
              </div>

              <div className="flex flex-wrap gap-1.5 pt-1">
                {sub.episodes.map((ep) => {
                  const meta = episodeStatusMeta(ep.status);
                  return (
                    <span
                      key={ep.id}
                      title={`${formatEpisodeCode(ep.season, ep.episode)} · ${meta.label}${ep.air_date ? ` · 播出 ${ep.air_date}` : ""}`}
                      className={`inline-flex items-center gap-1 rounded px-2 py-0.5 font-mono text-[11px] font-medium ring-1 ${meta.className}`}
                    >
                      {formatEpisodeCode(ep.season, ep.episode)}
                    </span>
                  );
                })}
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
