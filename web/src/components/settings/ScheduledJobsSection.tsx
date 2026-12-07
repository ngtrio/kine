import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  Check,
  Clock,
  Play,
  RefreshCw,
  RotateCcw,
  Save,
} from "lucide-react";
import { api, type ScheduledJobView } from "../../api/client";
import { Badge } from "../Badge";
import { extractErrorMessage, formatDateTime } from "../../lib/format";

type IntervalUnit = "s" | "m" | "h";

interface IntervalDraft {
  value: string;
  unit: IntervalUnit;
}

function splitSeconds(secs: number): IntervalDraft {
  if (secs >= 3600 && secs % 3600 === 0) {
    return { value: String(secs / 3600), unit: "h" };
  }
  if (secs >= 60 && secs % 60 === 0) {
    return { value: String(secs / 60), unit: "m" };
  }
  return { value: String(secs), unit: "s" };
}

function draftToSeconds(draft: IntervalDraft): number | null {
  const n = Number(draft.value);
  if (!Number.isFinite(n) || n <= 0) return null;
  const mult = draft.unit === "h" ? 3600 : draft.unit === "m" ? 60 : 1;
  return Math.round(n * mult);
}

function formatDurationSecs(secs: number): string {
  if (secs >= 86400 && secs % 86400 === 0) return `${secs / 86400} 天`;
  if (secs >= 3600 && secs % 3600 === 0) return `${secs / 3600} 小时`;
  if (secs >= 60 && secs % 60 === 0) return `${secs / 60} 分钟`;
  return `${secs} 秒`;
}

function formatDurationMs(ms: number | null): string {
  if (ms === null || ms === undefined) return "—";
  if (ms < 1000) return `${ms} ms`;
  return `${(ms / 1000).toFixed(2)} s`;
}

function jobStatusBadge(job: ScheduledJobView) {
  if (job.running) {
    return {
      label: "运行中",
      dotClass: "bg-kine-accent animate-pulse",
      className: "bg-kine-accent/14 text-kine-accent-text ring-kine-accent/35 font-tech",
    };
  }
  if (!job.enabled) {
    return {
      label: "已停用",
      dotClass: "bg-kine-faint",
      className: "bg-kine-surface-2 text-kine-muted ring-kine-line/14 font-tech",
    };
  }
  if (job.last_status === "error") {
    return {
      label: "上次异常",
      dotClass: "bg-kine-crimson",
      className: "bg-kine-crimson/14 text-kine-crimson-text ring-kine-crimson/35 font-tech",
    };
  }
  if (job.last_status === "ok") {
    return {
      label: "运行正常",
      dotClass: "bg-kine-sage",
      className: "bg-kine-sage/12 text-kine-sage-text ring-kine-sage/30 font-tech",
    };
  }
  return {
    label: "等待首次执行",
    dotClass: "bg-kine-secondary",
    className: "bg-kine-surface-2 text-kine-secondary ring-kine-line/14 font-tech",
  };
}

export function ScheduledJobsSection() {
  const queryClient = useQueryClient();
  const [drafts, setDrafts] = useState<Record<string, IntervalDraft>>({});
  const [runningKey, setRunningKey] = useState<string | null>(null);
  const [savingKey, setSavingKey] = useState<string | null>(null);
  const [banner, setBanner] = useState<{ ok: boolean; text: string } | null>(null);

  const {
    data: jobs = [],
    isLoading,
    isFetching,
    refetch,
  } = useQuery({
    queryKey: ["scheduled-jobs"],
    queryFn: api.listScheduledJobs,
    refetchInterval: (query) =>
      query.state.data?.some((j) => j.running) ? 3000 : 15000,
  });

  useEffect(() => {
    if (!jobs.length) return;
    setDrafts((prev) => {
      const next = { ...prev };
      for (const job of jobs) {
        if (!next[job.job_key]) {
          next[job.job_key] = splitSeconds(job.interval_secs);
        }
      }
      return next;
    });
  }, [jobs]);

  const updateMutation = useMutation({
    mutationFn: async (args: {
      job: ScheduledJobView;
      enabled?: boolean;
      interval_secs?: number;
    }) => {
      setSavingKey(args.job.job_key);
      return api.updateScheduledJob(args.job.job_key, {
        enabled: args.enabled,
        interval_secs: args.interval_secs,
      });
    },
    onSuccess: async (updated) => {
      setDrafts((prev) => ({
        ...prev,
        [updated.job_key]: splitSeconds(updated.interval_secs),
      }));
      setBanner({
        ok: true,
        text: `已更新「${updated.name}」：${updated.enabled ? `每 ${formatDurationSecs(updated.interval_secs)} 执行` : "已暂停调度"}（已热生效）`,
      });
      await queryClient.invalidateQueries({ queryKey: ["scheduled-jobs"] });
    },
    onError: (err) =>
      setBanner({ ok: false, text: extractErrorMessage(err, "更新定时任务失败") }),
    onSettled: () => setSavingKey(null),
  });

  const runNowMutation = useMutation({
    mutationFn: async (job: ScheduledJobView) => {
      setRunningKey(job.job_key);
      return api.runScheduledJob(job.job_key);
    },
    onSuccess: async (res) => {
      setBanner({
        ok: res.last_status !== "error",
        text:
          res.last_status === "error"
            ? `「${res.name}」执行失败：${res.last_error ?? "未知错误"}`
            : `「${res.name}」执行完成（${formatDurationMs(res.last_duration_ms)}）：${res.last_summary ?? "正常"}`,
      });
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["scheduled-jobs"] }),
        queryClient.invalidateQueries({ queryKey: ["dashboard"] }),
        queryClient.invalidateQueries({ queryKey: ["sites"] }),
        queryClient.invalidateQueries({ queryKey: ["downloads"] }),
        queryClient.invalidateQueries({ queryKey: ["subscriptions"] }),
      ]);
    },
    onError: (err) =>
      setBanner({ ok: false, text: extractErrorMessage(err, "触发定时任务失败") }),
    onSettled: () => setRunningKey(null),
  });

  const enabledCount = jobs.filter((j) => j.enabled).length;
  const activeCount = jobs.filter((j) => j.running).length;
  const errorCount = jobs.filter((j) => j.enabled && j.last_status === "error").length;

  return (
    <div className="max-w-4xl space-y-5">
      {/* Header strip */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="space-y-1">
          <div className="flex flex-wrap items-center gap-2 text-xs text-kine-muted">
            <span>
              已启用 <strong className="font-tech text-kine-ink">{enabledCount}</strong> /{" "}
              {jobs.length} 项后台任务
            </span>
            {activeCount > 0 && (
              <Badge className="bg-kine-accent/14 text-kine-accent-text ring-kine-accent/35 font-tech">
                {activeCount} 项运行中
              </Badge>
            )}
            {errorCount > 0 && (
              <Badge className="bg-kine-crimson/14 text-kine-crimson-text ring-kine-crimson/35 font-tech">
                {errorCount} 项最近异常
              </Badge>
            )}
          </div>
          <p className="text-[11px] text-kine-faint">
            修改开关或执行间隔后立即热生效，无需重启服务；单任务具备防重入锁，手动触发不会与定时循环冲突。
          </p>
        </div>

        <button
          type="button"
          onClick={() => refetch()}
          disabled={isFetching}
          className="kine-btn-ghost px-3 py-1.5 text-xs"
        >
          <RefreshCw className={`h-3.5 w-3.5 ${isFetching ? "animate-spin" : ""}`} />
          刷新状态
        </button>
      </div>

      {banner && (
        <div
          className={`flex items-center gap-2 rounded border px-3.5 py-2.5 text-xs ${
            banner.ok
              ? "border-kine-sage/40 bg-kine-sage/10 text-kine-sage-text"
              : "border-kine-crimson/40 bg-kine-crimson/12 text-kine-crimson-text"
          }`}
        >
          {banner.ok ? (
            <Check className="h-3.5 w-3.5 shrink-0" />
          ) : (
            <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
          )}
          <span>{banner.text}</span>
        </div>
      )}

      {isLoading ? (
        <div className="py-10 font-tech text-xs text-kine-muted">LOADING SCHEDULED JOBS...</div>
      ) : (
        <div className="space-y-3">
          {jobs.map((job) => {
            const draft = drafts[job.job_key] ?? splitSeconds(job.interval_secs);
            const draftSecs = draftToSeconds(draft);
            const isDirty = draftSecs !== null && draftSecs !== job.interval_secs;
            const isOutOfRange =
              draftSecs === null ||
              draftSecs < job.min_interval_secs ||
              draftSecs > job.max_interval_secs;
            const badge = jobStatusBadge(job);
            const isTriggering = job.running || runningKey === job.job_key;
            const isSaving = savingKey === job.job_key;

            return (
              <div
                key={job.job_key}
                className="rounded border border-kine-line/12 bg-kine-surface p-4 transition hover:border-kine-line/22"
              >
                {/* Row 1: Title + Status + Controls */}
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <Clock className="h-4 w-4 text-kine-accent shrink-0" />
                      <h3 className="text-sm font-medium text-kine-ink">{job.name}</h3>
                      <span className="font-tech text-[10px] text-kine-faint">
                        {job.job_key}
                      </span>
                      <Badge className={badge.className}>
                        <span className={`h-1.5 w-1.5 rounded-[1px] ${badge.dotClass}`} />
                        {badge.label}
                      </Badge>
                    </div>
                    <p className="mt-1.5 text-xs leading-relaxed text-kine-muted">
                      {job.description}
                    </p>
                  </div>

                  <div className="flex items-center gap-2 shrink-0">
                    <label className="inline-flex cursor-pointer items-center gap-2 rounded border border-kine-line/14 bg-kine-bg px-2.5 py-1.5 text-xs text-kine-body">
                      <input
                        type="checkbox"
                        checked={job.enabled}
                        disabled={isSaving}
                        onChange={(e) => {
                          setBanner(null);
                          updateMutation.mutate({ job, enabled: e.target.checked });
                        }}
                        className="kine-check"
                      />
                      <span>{job.enabled ? "已启用" : "已停用"}</span>
                    </label>

                    <button
                      type="button"
                      disabled={isTriggering}
                      onClick={() => {
                        setBanner(null);
                        runNowMutation.mutate(job);
                      }}
                      className="kine-btn-primary px-3 py-1.5 text-xs"
                    >
                      {isTriggering ? (
                        <RefreshCw className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Play className="h-3.5 w-3.5" />
                      )}
                      {isTriggering ? "执行中..." : "立即执行"}
                    </button>
                  </div>
                </div>

                {/* Row 2: Interval configuration */}
                <div className="mt-3.5 flex flex-wrap items-center justify-between gap-3 border-t border-kine-line/10 pt-3">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-xs text-kine-secondary">执行间隔</span>
                    <div className="inline-flex items-center gap-1.5">
                      <input
                        type="number"
                        min={1}
                        step={1}
                        value={draft.value}
                        onChange={(e) =>
                          setDrafts((prev) => ({
                            ...prev,
                            [job.job_key]: { ...draft, value: e.target.value },
                          }))
                        }
                        className="kine-input w-20 py-1 font-tech text-xs"
                      />
                      <select
                        value={draft.unit}
                        onChange={(e) =>
                          setDrafts((prev) => ({
                            ...prev,
                            [job.job_key]: {
                              ...draft,
                              unit: e.target.value as IntervalUnit,
                            },
                          }))
                        }
                        className="kine-select py-1 text-xs"
                      >
                        <option value="s">秒</option>
                        <option value="m">分钟</option>
                        <option value="h">小时</option>
                      </select>
                    </div>

                    <button
                      type="button"
                      disabled={!isDirty || isOutOfRange || isSaving}
                      onClick={() => {
                        if (draftSecs === null) return;
                        setBanner(null);
                        updateMutation.mutate({ job, interval_secs: draftSecs });
                      }}
                      className={`inline-flex items-center gap-1 rounded border px-2.5 py-1 text-xs transition ${
                        isDirty && !isOutOfRange
                          ? "border-kine-accent/50 bg-kine-accent/15 text-kine-accent-text hover:bg-kine-accent/25"
                          : "border-kine-line/12 bg-kine-bg text-kine-faint cursor-not-allowed"
                      }`}
                    >
                      <Save className="h-3 w-3" />
                      保存
                    </button>

                    {job.interval_secs !== job.default_interval_secs && (
                      <button
                        type="button"
                        disabled={isSaving}
                        onClick={() => {
                          setBanner(null);
                          updateMutation.mutate({
                            job,
                            interval_secs: job.default_interval_secs,
                          });
                        }}
                        className="kine-btn-ghost px-2 py-1 text-[11px]"
                        title={`恢复默认（${formatDurationSecs(job.default_interval_secs)}）`}
                      >
                        <RotateCcw className="h-3 w-3" />
                        恢复默认
                      </button>
                    )}

                    <span
                      className={`font-tech text-[10px] ${
                        isOutOfRange ? "text-kine-crimson-text" : "text-kine-faint"
                      }`}
                    >
                      允许 {formatDurationSecs(job.min_interval_secs)} ~{" "}
                      {formatDurationSecs(job.max_interval_secs)}（默认{" "}
                      {formatDurationSecs(job.default_interval_secs)}）
                    </span>
                  </div>
                </div>

                {/* Row 3: Telemetry strip */}
                <div className="mt-3 grid gap-2 rounded border border-kine-line/10 bg-kine-bg px-3 py-2 font-tech text-[11px] sm:grid-cols-3">
                  <div>
                    <span className="text-kine-faint">上次执行：</span>
                    <span className="text-kine-body">
                      {job.last_finished_at ? formatDateTime(job.last_finished_at) : "尚未执行"}
                    </span>
                    {job.last_duration_ms !== null && (
                      <span className="ml-1.5 text-kine-muted">
                        ({formatDurationMs(job.last_duration_ms)})
                      </span>
                    )}
                  </div>
                  <div>
                    <span className="text-kine-faint">下次计划：</span>
                    <span className="text-kine-body">
                      {!job.enabled
                        ? "已暂停"
                        : job.running
                          ? "执行中..."
                          : job.next_run_at
                            ? formatDateTime(job.next_run_at)
                            : "排期中"}
                    </span>
                  </div>
                  <div className="truncate" title={job.last_error ?? job.last_summary ?? undefined}>
                    <span className="text-kine-faint">最近结果：</span>
                    {job.last_error ? (
                      <span className="text-kine-crimson-text">{job.last_error}</span>
                    ) : job.last_summary ? (
                      <span className="text-kine-sage-text">{job.last_summary}</span>
                    ) : (
                      <span className="text-kine-muted">—</span>
                    )}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
