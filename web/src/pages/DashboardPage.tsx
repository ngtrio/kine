import { useMemo, useState } from "react";
import { Link, useNavigate } from "@tanstack/react-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ArrowRight,
  CheckCircle2,
  Search,
  ShieldAlert,
  Wrench,
} from "lucide-react";
import { api, type MediaType } from "../api/client";
import { Badge } from "../components/Badge";
import { MediaPoster } from "../components/MediaPoster";
import {
  episodeStatusMeta,
  formatBytes,
  formatDateTime,
  formatEpisodeCode,
  formatNumber,
  formatRatio,
  healthMeta,
} from "../lib/format";

export function DashboardPage() {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [quickQuery, setQuickQuery] = useState("");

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

  const { data: subscriptions = [] } = useQuery({
    queryKey: ["subscriptions"],
    queryFn: api.listSubscriptions,
    refetchInterval: 30_000,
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
    let healthy = 0;
    for (const s of sites) {
      if (s.health_status === "healthy" || s.health_status === "ok") healthy += 1;
      if (s.latest_stats) {
        uploaded += s.latest_stats.uploaded_bytes;
        downloaded += s.latest_stats.downloaded_bytes;
        bonus += s.latest_stats.bonus;
        hrActive += s.latest_stats.hr_active_count;
        seedingCount += s.latest_stats.seeding_count;
      }
    }
    return { uploaded, downloaded, bonus, hrActive, seedingCount, healthy };
  }, [sites]);

  const spotlightSub = useMemo(() => {
    return (
      subscriptions.find((s) => s.status === "active") ??
      subscriptions[0] ??
      null
    );
  }, [subscriptions]);

  const tvSubs = useMemo(
    () => subscriptions.filter((s) => s.episodes.length > 0).slice(0, 4),
    [subscriptions],
  );

  if (isLoading) {
    return (
      <div className="p-8 font-tech text-xs tracking-widest text-kine-muted">
        LOADING SCREENING TELEMETRY...
      </div>
    );
  }
  if (error || !data) {
    return (
      <div className="m-6 rounded border border-kine-crimson/40 bg-kine-crimson/12 p-4 text-xs text-kine-crimson-text">
        加载总览失败，请检查后端服务状态。
      </div>
    );
  }

  return (
    <div className="divide-y divide-kine-line/10">
      {/* Row 1: Flush 4-Cell Brass Telemetry Ribbon */}
      <section className="grid grid-cols-2 divide-x divide-y divide-kine-line/10 bg-kine-surface sm:grid-cols-4 sm:divide-y-0">
        <Link
          to="/sites"
          className="group block px-5 py-4 transition hover:bg-kine-surface-active"
        >
          <div className="font-tech text-[10px] uppercase tracking-[0.18em] text-kine-muted">
            全站累计上传
          </div>
          <div className="mt-1.5 font-tech text-2xl font-semibold text-kine-sage">
            {formatBytes(siteTotals.uploaded)}
          </div>
          <div className="mt-0.5 flex items-center justify-between font-tech text-[10px] text-kine-faint">
            <span>↓ {formatBytes(siteTotals.downloaded)}</span>
            <ArrowRight className="h-3 w-3 opacity-0 transition group-hover:translate-x-0.5 group-hover:text-kine-accent group-hover:opacity-100" />
          </div>
        </Link>

        <Link
          to="/subscriptions"
          className="group block px-5 py-4 transition hover:bg-kine-surface-active"
        >
          <div className="font-tech text-[10px] uppercase tracking-[0.18em] text-kine-muted">
            魔力与保种
          </div>
          <div className="mt-1.5 font-tech text-2xl font-semibold text-kine-accent">
            {formatNumber(siteTotals.bonus)}
          </div>
          <div className="mt-0.5 flex items-center justify-between font-tech text-[10px] text-kine-faint">
            <span>
              {siteTotals.seedingCount} 保种 · {data.counts.subscriptions_active} 追更
            </span>
            <ArrowRight className="h-3 w-3 opacity-0 transition group-hover:translate-x-0.5 group-hover:text-kine-accent group-hover:opacity-100" />
          </div>
        </Link>

        <Link
          to="/sites"
          className="group block px-5 py-4 transition hover:bg-kine-surface-active"
        >
          <div className="font-tech text-[10px] uppercase tracking-[0.18em] text-kine-muted">
            站点与风控
          </div>
          <div className="mt-1.5 font-tech text-2xl font-semibold text-kine-ink">
            {data.counts.sites_enabled}
            <span className="text-base text-kine-faint"> / {data.counts.sites_total}</span>
          </div>
          <div className="mt-0.5 flex items-center justify-between font-tech text-[10px]">
            {siteTotals.hrActive > 0 ? (
              <span className="text-kine-crimson-text">活跃 H&amp;R {siteTotals.hrActive}</span>
            ) : (
              <span className="text-kine-faint">{data.counts.scoring_profiles} 套打分档位</span>
            )}
            <ArrowRight className="h-3 w-3 text-kine-muted opacity-0 transition group-hover:translate-x-0.5 group-hover:text-kine-accent group-hover:opacity-100" />
          </div>
        </Link>

        <Link
          to="/transfers"
          search={{ tab: "pending" }}
          className="group block px-5 py-4 transition hover:bg-kine-surface-active"
        >
          <div className="font-tech text-[10px] uppercase tracking-[0.18em] text-kine-accent">
            待人工识别
          </div>
          <div
            className={`mt-1.5 font-tech text-2xl font-semibold ${
              data.counts.manual_pending > 0 ? "text-kine-accent-text" : "text-kine-ink"
            }`}
          >
            {data.counts.manual_pending}
          </div>
          <div className="mt-0.5 flex items-center justify-between font-tech text-[10px] text-kine-muted">
            <span>
              {data.counts.unacked_alerts > 0
                ? `${data.counts.unacked_alerts} 条未读告警`
                : data.proxy_configured
                  ? "代理池已就绪"
                  : "当前直连模式"}
            </span>
            <ArrowRight className="h-3 w-3 transition group-hover:translate-x-0.5 group-hover:text-kine-accent" />
          </div>
        </Link>
      </section>

      {/* Pending Manual Queue Quick Callout */}
      {data.counts.manual_pending > 0 && (
        <div className="flex flex-wrap items-center justify-between gap-3 bg-kine-banner-warn px-5 py-3">
          <div className="flex items-center gap-2.5 text-xs text-kine-accent-text">
            <Wrench className="h-4 w-4 shrink-0 text-kine-accent" />
            <span>
              当前有{" "}
              <strong className="font-tech text-sm text-kine-ink">
                {data.counts.manual_pending}
              </strong>{" "}
              个低置信度下载文件等待人工确认 TMDB ID 并触发同盘硬链接入库。
            </span>
          </div>
          <Link
            to="/transfers"
            search={{ tab: "pending" }}
            className="kine-btn-primary py-1.5 text-xs"
          >
            前往处理队列
            <ArrowRight className="h-3.5 w-3.5" />
          </Link>
        </div>
      )}

      {/* Row 2: Cinema Screening Spotlight + Instant TMDB Search */}
      <section className="relative overflow-hidden bg-kine-surface px-5 py-6">
        <div
          className="pointer-events-none absolute -right-16 -top-20 h-64 w-64 rounded-full opacity-20 blur-3xl"
          style={{ background: "var(--kine-accent)" }}
        />

        <div className="relative z-10 flex flex-col gap-6 xl:flex-row xl:items-center xl:justify-between">
          {spotlightSub ? (
            <div className="flex items-center gap-4 sm:gap-5">
              <div className="h-26 w-18 shrink-0 overflow-hidden rounded-[2px] border border-kine-line/15 bg-kine-bg p-0.5">
                <MediaPoster
                  title={spotlightSub.title}
                  originalTitle={spotlightSub.original_title}
                  year={spotlightSub.year}
                  mediaType={spotlightSub.media_type}
                  posterPath={spotlightSub.poster_path}
                  size="w185"
                  compact
                  className="h-full w-full"
                />
              </div>
              <div className="min-w-0 space-y-1.5">
                <div className="font-tech text-[10px] uppercase tracking-[0.22em] text-kine-accent">
                  SPOTLIGHT · 焦点追更片目
                </div>
                <div className="flex flex-wrap items-baseline gap-2.5">
                  <h1 className="font-editorial text-2xl text-kine-ink">
                    {spotlightSub.title}
                  </h1>
                  {spotlightSub.original_title &&
                    spotlightSub.original_title !== spotlightSub.title && (
                      <span className="font-editorial italic text-sm text-kine-secondary">
                        {spotlightSub.original_title}
                      </span>
                    )}
                </div>
                <div className="flex flex-wrap items-center gap-3 font-tech text-[11px] text-kine-secondary">
                  <span>TMDB #{spotlightSub.tmdb_id}</span>
                  {spotlightSub.imdb_id && <span>{spotlightSub.imdb_id}</span>}
                  <button
                    type="button"
                    onClick={() => {
                      const mt: MediaType = spotlightSub.media_type === "tv" ? "tv" : "movie";
                      void navigate({
                        to: "/discover",
                        search: { tab: "tmdb", tmdbId: spotlightSub.tmdb_id, mediaType: mt },
                      });
                    }}
                    className="inline-flex items-center gap-1 text-kine-accent hover:text-kine-accent-text"
                  >
                    打开多站打分台 <ArrowRight className="h-3 w-3" />
                  </button>
                </div>
              </div>
            </div>
          ) : (
            <div className="space-y-1.5">
              <div className="font-tech text-[10px] uppercase tracking-[0.22em] text-kine-accent">
                SCREENING DECK · 暗房精密控制台
              </div>
              <h1 className="font-editorial text-2xl text-kine-ink sm:text-3xl">
                私人 PT 影音收藏与多站选种
              </h1>
              <p className="text-xs text-kine-secondary">
                多站原生引擎选种打分 · Transmission 联动 · 同盘零拷贝硬链入库与 Emby 局部刷新
              </p>
            </div>
          )}

          {/* Direct Quick Search Form */}
          <form
            className="flex w-full max-w-md items-center gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              const q = quickQuery.trim();
              if (!q) {
                void navigate({ to: "/discover" });
                return;
              }
              void navigate({ to: "/discover", search: { tab: "tmdb", q } });
            }}
          >
            <div className="relative flex-1">
              <Search className="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-kine-muted" />
              <input
                type="text"
                value={quickQuery}
                onChange={(e) => setQuickQuery(e.target.value)}
                placeholder="输入片名快速搜 TMDB 选种..."
                className="kine-input h-9 pl-9"
              />
            </div>
            <button type="submit" className="kine-btn-primary h-9 shrink-0 px-4">
              搜片选种
            </button>
          </form>
        </div>
      </section>

      {/* Row 3: Precision 2-Column Split — Tracker Matrix (Left) + Chasing Sequencer & Events (Right) */}
      <section className="grid divide-y divide-kine-line/10 xl:grid-cols-12 xl:divide-x xl:divide-y-0">
        {/* Left 6 Cols: PT Tracker Node Matrix */}
        <div className="divide-y divide-kine-line/8 xl:col-span-6">
          <div className="flex items-center justify-between bg-kine-surface px-5 py-3">
            <div className="flex items-center gap-2.5">
              <span className="font-tech text-[10px] uppercase tracking-[0.2em] text-kine-secondary">
                PT 站点节点矩阵
              </span>
              {siteTotals.hrActive > 0 && (
                <Badge className="bg-kine-crimson/18 text-kine-crimson-text ring-kine-crimson/40 font-tech">
                  <ShieldAlert className="h-3 w-3" /> HR {siteTotals.hrActive}
                </Badge>
              )}
            </div>
            <Link
              to="/sites"
              className="inline-flex items-center gap-1 font-tech text-[10px] uppercase tracking-wider text-kine-accent hover:text-kine-accent-text"
            >
              管理全部 <ArrowRight className="h-3 w-3" />
            </Link>
          </div>

          {sites.length === 0 ? (
            <div className="px-5 py-10 text-center text-xs text-kine-muted">
              暂未接入 PT 站点，前往{" "}
              <Link to="/sites" className="text-kine-accent underline underline-offset-2">
                站点管理
              </Link>{" "}
              配置 M-Team 或 NexusPHP 站点
            </div>
          ) : (
            sites.map((site) => {
              const hm = healthMeta(site.health_status);
              return (
                <Link
                  key={site.id}
                  to="/sites"
                  className="flex items-center justify-between gap-3 px-5 py-3 transition hover:bg-kine-surface-2"
                >
                  <div className="flex min-w-0 items-center gap-3">
                    <span className={`h-2 w-2 shrink-0 rounded-[1px] ${hm.dotClass}`} />
                    <div className="min-w-0">
                      <div className="flex items-center gap-2">
                        <span className="truncate text-xs font-medium text-kine-ink">
                          {site.name}
                        </span>
                        <span className="font-tech text-[10px] text-kine-faint">
                          {site.rate_limit_ms}ms
                        </span>
                        {!site.enabled && (
                          <Badge className="bg-kine-surface-2 text-kine-muted ring-kine-line/10">
                            禁用
                          </Badge>
                        )}
                      </div>
                      {site.last_error && (
                        <div className="truncate text-[11px] text-kine-crimson-text">
                          {site.last_error}
                        </div>
                      )}
                    </div>
                  </div>

                  <div className="flex shrink-0 items-center gap-4 font-tech text-[11px]">
                    {site.latest_stats ? (
                      <>
                        <span className="text-kine-sage">
                          ↑{formatBytes(site.latest_stats.uploaded_bytes)}
                        </span>
                        <span className="text-kine-secondary">
                          R {formatRatio(site.latest_stats.ratio)}
                        </span>
                        {site.latest_stats.hr_active_count > 0 && (
                          <Badge className="bg-kine-crimson/18 text-kine-crimson-text ring-kine-crimson/40 font-tech">
                            HR {site.latest_stats.hr_active_count}
                          </Badge>
                        )}
                      </>
                    ) : (
                      <span className="text-kine-faint">{hm.label}</span>
                    )}
                  </div>
                </Link>
              );
            })
          )}
        </div>

        {/* Right 6 Cols: Tactile Episode Step Sequencer + System Event Feed */}
        <div className="divide-y divide-kine-line/8 xl:col-span-6">
          {/* Episode Sequencer (when TV subscriptions exist) */}
          {tvSubs.length > 0 && (
            <div>
              <div className="flex items-center justify-between bg-kine-surface px-5 py-3">
                <span className="font-tech text-[10px] uppercase tracking-[0.2em] text-kine-secondary">
                  剧集追更步进矩阵
                </span>
                <Link
                  to="/subscriptions"
                  className="inline-flex items-center gap-1 font-tech text-[10px] uppercase tracking-wider text-kine-accent hover:text-kine-accent-text"
                >
                  全部订阅 <ArrowRight className="h-3 w-3" />
                </Link>
              </div>
              <div className="space-y-4 p-5">
                {tvSubs.map((sub) => {
                  const bySeason = new Map<number, typeof sub.episodes>();
                  for (const ep of sub.episodes) {
                    const list = bySeason.get(ep.season);
                    if (list) list.push(ep);
                    else bySeason.set(ep.season, [ep]);
                  }
                  const seasons = Array.from(bySeason.entries()).sort(([a], [b]) => a - b);
                  const totalDone = sub.episodes.filter(
                    (e) => e.status === "in_emby" || e.status === "organized",
                  ).length;
                  return (
                    <div key={sub.id} className="space-y-2.5">
                      <div className="flex items-baseline justify-between gap-2">
                        <Link
                          to="/discover"
                          search={{
                            tab: "tmdb",
                            tmdbId: sub.tmdb_id,
                            mediaType: "tv",
                            season: sub.season_number ?? 0,
                          }}
                          className="font-editorial truncate text-sm text-kine-ink transition hover:text-kine-accent-text"
                        >
                          {sub.title}
                          <span className="ml-2 font-tech text-[10px] text-kine-muted">
                            {sub.season_number != null
                              ? `S${String(sub.season_number).padStart(2, "0")}`
                              : `全季 · ${seasons.length} 季`}
                          </span>
                        </Link>
                        <span className="shrink-0 font-tech text-[10px] text-kine-secondary">
                          {totalDone}/{sub.episodes.length}
                        </span>
                      </div>

                      <div className="space-y-2">
                        {seasons.map(([seasonNum, eps]) => {
                          const sDone = eps.filter(
                            (e) => e.status === "in_emby" || e.status === "organized",
                          ).length;
                          const shown = eps.slice(0, 24);
                          const overflow = eps.length - shown.length;
                          return (
                            <div key={seasonNum} className="space-y-1">
                              {seasons.length > 1 && (
                                <div className="flex items-center justify-between font-tech text-[10px] text-kine-muted">
                                  <Link
                                    to="/discover"
                                    search={{
                                      tab: "tmdb",
                                      tmdbId: sub.tmdb_id,
                                      mediaType: "tv",
                                      season: seasonNum,
                                    }}
                                    className="text-kine-accent-text hover:underline"
                                  >
                                    S{String(seasonNum).padStart(2, "0")}
                                  </Link>
                                  <span>
                                    {sDone}/{eps.length}
                                  </span>
                                </div>
                              )}
                              <div className="grid grid-cols-6 gap-1 sm:grid-cols-12">
                                {shown.map((ep) => {
                                  const meta = episodeStatusMeta(ep.status);
                                  return (
                                    <div
                                      key={ep.id}
                                      title={`${formatEpisodeCode(ep.season, ep.episode)} · ${meta.label}`}
                                      className={`rounded-[2px] border py-1 text-center font-tech text-[10px] ${meta.padClass}`}
                                    >
                                      {String(ep.episode).padStart(2, "0")}
                                    </div>
                                  );
                                })}
                                {overflow > 0 && (
                                  <div
                                    title={`该季还有 ${overflow} 集，前往订阅页查看全部`}
                                    className="rounded-[2px] border border-kine-line/12 py-1 text-center font-tech text-[10px] text-kine-muted"
                                  >
                                    +{overflow}
                                  </div>
                                )}
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          )}

          {/* System Events & Alerts Feed */}
          <div>
            <div className="flex items-center justify-between bg-kine-surface px-5 py-3">
              <span className="font-tech text-[10px] uppercase tracking-[0.2em] text-kine-secondary">
                系统事件与站内告警中心
              </span>
              <span className="font-tech text-[10px] text-kine-faint">
                {data.counts.unacked_alerts} 未读
              </span>
            </div>

            {data.recent_events.length === 0 ? (
              <div className="px-5 py-10 text-center text-xs text-kine-muted">
                暂无事件记录
              </div>
            ) : (
              <div className="divide-y divide-kine-line/8">
                {data.recent_events.map((ev) => {
                  const levelCls =
                    ev.level === "error"
                      ? "text-kine-crimson-text"
                      : ev.level === "warn"
                        ? "text-kine-accent"
                        : "text-kine-sage";
                  return (
                    <div
                      key={ev.id}
                      className="flex items-start justify-between gap-4 px-5 py-3.5 transition hover:bg-kine-surface-2"
                    >
                      <div className="min-w-0 space-y-1">
                        <div className="flex flex-wrap items-center gap-2 font-tech text-[10px] uppercase">
                          <span className={`font-semibold ${levelCls}`}>{ev.level}</span>
                          <span className="text-kine-faint">/ {ev.category}</span>
                          <span className="text-kine-faint">
                            {formatDateTime(ev.created_at).slice(5, 16)}
                          </span>
                        </div>
                        <div className="text-xs font-medium text-kine-ink">{ev.title}</div>
                        <div className="text-[11px] leading-relaxed text-kine-muted">
                          {ev.message}
                        </div>
                      </div>

                      <div className="shrink-0 pt-0.5">
                        {ev.acknowledged ? (
                          <span className="inline-flex items-center gap-1 font-tech text-[10px] text-kine-faint">
                            <CheckCircle2 className="h-3 w-3 text-kine-sage" />
                            已读
                          </span>
                        ) : (
                          <button
                            type="button"
                            onClick={() => ackMutation.mutate(ev.id)}
                            disabled={ackMutation.isPending}
                            className="rounded border border-kine-line/16 px-2.5 py-1 font-tech text-[10px] text-kine-body transition hover:border-kine-accent hover:text-kine-accent-text disabled:opacity-45"
                          >
                            确认
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        </div>
      </section>
    </div>
  );
}
