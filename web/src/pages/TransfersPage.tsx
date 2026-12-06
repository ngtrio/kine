import { useEffect, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  createColumnHelper,
  flexRender,
  getCoreRowModel,
  useReactTable,
} from "@tanstack/react-table";
import {
  AlertCircle,
  ArrowRight,
  CheckCircle2,
  Download,
  FolderGit2,
  RefreshCw,
  Search,
  Wrench,
} from "lucide-react";
import {
  api,
  type DownloadTask,
  type MediaTransfer,
  type MediaType,
  type TmdbSearchResult,
} from "../api/client";
import { Badge } from "../components/Badge";
import {
  downloadStatusMeta,
  extractErrorMessage,
  formatBytes,
  formatDateTime,
  formatEpisodeCode,
  transferStatusMeta,
} from "../lib/format";

export type TransfersTab = "downloads" | "transfers" | "pending";

interface TransfersPageProps {
  initialTab?: TransfersTab;
}

const downloadColumnHelper = createColumnHelper<DownloadTask>();
const transferColumnHelper = createColumnHelper<MediaTransfer>();

export function TransfersPage({ initialTab = "downloads" }: TransfersPageProps) {
  const queryClient = useQueryClient();
  const [activeTab, setActiveTab] = useState<TransfersTab>(initialTab);
  const [transferStatusFilter, setTransferStatusFilter] = useState<string>("all");
  const [banner, setBanner] = useState<{ ok: boolean; text: string } | null>(null);

  useEffect(() => {
    setActiveTab(initialTab);
  }, [initialTab]);

  const {
    data: downloads = [],
    isLoading: downloadsLoading,
    isFetching: downloadsFetching,
    refetch: refetchDownloads,
  } = useQuery({
    queryKey: ["downloads"],
    queryFn: api.listDownloads,
    refetchInterval: 10_000,
  });

  const { data: downloaders = [] } = useQuery({
    queryKey: ["downloaders"],
    queryFn: api.listDownloaders,
  });

  const {
    data: transfers = [],
    isLoading: transfersLoading,
    refetch: refetchTransfers,
  } = useQuery({
    queryKey: ["transfers"],
    queryFn: api.listTransfers,
    refetchInterval: 30_000,
  });

  const {
    data: pendingTransfers = [],
    isLoading: pendingLoading,
    refetch: refetchPending,
  } = useQuery({
    queryKey: ["pending-transfers"],
    queryFn: api.listPendingTransfers,
    refetchInterval: 20_000,
  });

  const downloaderMap = useMemo(() => {
    const map = new Map<number, string>();
    for (const d of downloaders) map.set(d.id, d.name);
    return map;
  }, [downloaders]);

  const downloadColumns = useMemo(
    () => [
      downloadColumnHelper.accessor("title", {
        header: "任务标题 / Hash",
        cell: (info) => {
          const task = info.row.original;
          return (
            <div className="max-w-md space-y-1">
              <div className="font-tech break-all text-xs text-kine-ink">{task.title}</div>
              <div className="flex flex-wrap items-center gap-2 font-tech text-[10px] text-kine-muted">
                <span title={task.info_hash}>{task.info_hash.slice(0, 12)}</span>
                {task.tmdb_id && <span className="text-kine-accent">TMDB #{task.tmdb_id}</span>}
                {task.media_type && (
                  <span>{task.media_type === "tv" ? "TV" : "FILM"}</span>
                )}
              </div>
              {task.error_msg && (
                <div className="text-[11px] text-kine-crimson-text">{task.error_msg}</div>
              )}
            </div>
          );
        },
      }),
      downloadColumnHelper.accessor("source", {
        header: "来源 / 实例",
        cell: (info) => {
          const task = info.row.original;
          return (
            <div className="space-y-1">
              <Badge
                className={
                  task.source === "manual_takeover"
                    ? "bg-kine-accent/15 text-kine-accent-text ring-kine-accent/35"
                    : "bg-kine-surface-2 text-kine-body ring-kine-line/15"
                }
              >
                {task.source === "manual_takeover" ? "手动接管" : "应用推送"}
              </Badge>
              <div className="text-[11px] text-kine-muted">
                {downloaderMap.get(task.downloader_id) ?? `实例 #${task.downloader_id}`}
              </div>
            </div>
          );
        },
      }),
      downloadColumnHelper.accessor("status", {
        header: "状态",
        cell: (info) => {
          const meta = downloadStatusMeta(info.getValue());
          return <Badge className={meta.className}>{meta.label}</Badge>;
        },
      }),
      downloadColumnHelper.accessor("total_size_bytes", {
        header: "体积",
        cell: (info) => (
          <span className="whitespace-nowrap font-tech text-xs text-kine-body">
            {formatBytes(info.getValue())}
          </span>
        ),
      }),
      downloadColumnHelper.accessor("save_path", {
        header: "下载目录",
        cell: (info) => (
          <span
            className="block max-w-[220px] truncate font-tech text-[11px] text-kine-muted"
            title={info.getValue()}
          >
            {info.getValue()}
          </span>
        ),
      }),
      downloadColumnHelper.accessor("created_at", {
        header: "创建 / 完成时间",
        cell: (info) => {
          const task = info.row.original;
          return (
            <div className="whitespace-nowrap font-tech text-[11px] text-kine-muted">
              <div>创 {formatDateTime(task.created_at).slice(5, 16)}</div>
              {task.completed_at && (
                <div className="text-kine-sage">
                  完 {formatDateTime(task.completed_at).slice(5, 16)}
                </div>
              )}
            </div>
          );
        },
      }),
    ],
    [downloaderMap],
  );

  const downloadTable = useReactTable({
    data: downloads,
    columns: downloadColumns,
    getCoreRowModel: getCoreRowModel(),
  });

  const filteredTransfers = useMemo(() => {
    if (transferStatusFilter === "all") return transfers;
    return transfers.filter((t) => t.status === transferStatusFilter);
  }, [transfers, transferStatusFilter]);

  const transferColumns = useMemo(
    () => [
      transferColumnHelper.accessor("status", {
        header: "状态",
        cell: (info) => {
          const meta = transferStatusMeta(info.getValue());
          return <Badge className={meta.className}>{meta.label}</Badge>;
        },
      }),
      transferColumnHelper.display({
        id: "media_info",
        header: "媒体信息",
        cell: (info) => {
          const t = info.row.original;
          return (
            <div className="min-w-[110px] space-y-1 text-xs">
              <div className="flex items-center gap-1.5">
                {t.media_type && (
                  <Badge className="bg-kine-surface-2 text-kine-body ring-kine-line/15 font-tech">
                    {t.media_type === "tv" ? "TV" : "FILM"}
                  </Badge>
                )}
                {t.season != null && (
                  <span className="font-tech text-[11px] text-kine-accent">
                    {formatEpisodeCode(t.season, t.episode)}
                  </span>
                )}
              </div>
              {t.tmdb_id && (
                <div className="font-tech text-[10px] text-kine-muted">TMDB #{t.tmdb_id}</div>
              )}
            </div>
          );
        },
      }),
      transferColumnHelper.accessor("source_path", {
        header: "硬链接路径映射（IN 源路径 → OUT 媒体库）",
        cell: (info) => {
          const t = info.row.original;
          return (
            <div className="max-w-2xl space-y-1 font-tech text-[11px]">
              <div className="break-all text-kine-muted">{t.source_path}</div>
              {t.target_path && (
                <div className="flex items-start gap-1.5 text-kine-sage-text">
                  <ArrowRight className="mt-0.5 h-3 w-3 shrink-0 text-kine-sage" />
                  <span className="break-all">{t.target_path}</span>
                </div>
              )}
              {t.error_msg && (
                <div className="font-sans text-xs text-kine-crimson-text">{t.error_msg}</div>
              )}
            </div>
          );
        },
      }),
      transferColumnHelper.accessor("created_at", {
        header: "时间",
        cell: (info) => (
          <span className="whitespace-nowrap font-tech text-[11px] text-kine-muted">
            {formatDateTime(info.getValue()).slice(5, 16)}
          </span>
        ),
      }),
    ],
    [],
  );

  const transferTable = useReactTable({
    data: filteredTransfers,
    columns: transferColumns,
    getCoreRowModel: getCoreRowModel(),
  });

  const handleResolved = async (res: MediaTransfer) => {
    setBanner({
      ok: true,
      text: `人工整理成功：已硬链接至 ${res.target_path ?? "媒体库"}`,
    });
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: ["pending-transfers"] }),
      queryClient.invalidateQueries({ queryKey: ["transfers"] }),
      queryClient.invalidateQueries({ queryKey: ["downloads"] }),
      queryClient.invalidateQueries({ queryKey: ["dashboard"] }),
    ]);
  };

  return (
    <div className="divide-y divide-kine-line/10">
      {/* Page Header */}
      <div className="flex flex-wrap items-center justify-between gap-3 bg-kine-surface px-5 py-4">
        <div>
          <div className="font-tech text-[10px] uppercase tracking-[0.22em] text-kine-accent">
            04 // TRANSMISSION &amp; HARDLINK PATCHBAY
          </div>
          <h2 className="mt-0.5 font-editorial text-xl text-kine-ink">
            Transmission 下载与硬链接整理
          </h2>
        </div>

        <button
          type="button"
          onClick={() => {
            refetchDownloads();
            refetchTransfers();
            refetchPending();
          }}
          className="kine-btn-ghost py-2"
        >
          <RefreshCw className={`h-3.5 w-3.5 ${downloadsFetching ? "animate-spin" : ""}`} />
          刷新队列
        </button>
      </div>

      {/* Flush Hairline Tab Strip */}
      <div className="flex flex-wrap items-center justify-between gap-3 bg-kine-dock px-5 py-2.5">
        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            onClick={() => setActiveTab("downloads")}
            className={`inline-flex items-center gap-1.5 rounded px-3 py-1.5 text-xs font-medium transition ${
              activeTab === "downloads"
                ? "bg-kine-accent/14 text-kine-accent-text ring-1 ring-kine-accent/35"
                : "text-kine-muted hover:bg-kine-surface-active hover:text-kine-body"
            }`}
          >
            <Download className="h-3.5 w-3.5" />
            下载任务
            <span className="rounded-[2px] bg-kine-bg px-1.5 py-0.5 font-tech text-[10px]">
              {downloads.length}
            </span>
          </button>

          <button
            type="button"
            onClick={() => setActiveTab("transfers")}
            className={`inline-flex items-center gap-1.5 rounded px-3 py-1.5 text-xs font-medium transition ${
              activeTab === "transfers"
                ? "bg-kine-accent/14 text-kine-accent-text ring-1 ring-kine-accent/35"
                : "text-kine-muted hover:bg-kine-surface-active hover:text-kine-body"
            }`}
          >
            <FolderGit2 className="h-3.5 w-3.5" />
            硬链接入库历史
            <span className="rounded-[2px] bg-kine-bg px-1.5 py-0.5 font-tech text-[10px]">
              {transfers.length}
            </span>
          </button>

          <button
            type="button"
            onClick={() => setActiveTab("pending")}
            className={`inline-flex items-center gap-1.5 rounded px-3 py-1.5 text-xs font-medium transition ${
              activeTab === "pending"
                ? "bg-kine-accent/18 text-kine-accent-text ring-1 ring-kine-accent/45"
                : "text-kine-muted hover:bg-kine-surface-active hover:text-kine-body"
            }`}
          >
            <Wrench className="h-3.5 w-3.5" />
            待人工识别队列
            <span
              className={`rounded-[2px] px-1.5 py-0.5 font-tech text-[10px] ${
                pendingTransfers.length > 0
                  ? "bg-kine-accent/22 text-kine-accent-text"
                  : "bg-kine-bg text-kine-muted"
              }`}
            >
              {pendingTransfers.length}
            </span>
          </button>
        </div>

        <span className="inline-flex items-center gap-1.5 font-tech text-[10px] text-kine-muted">
          <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-kine-sage" />
          LIVE POLL 10S
        </span>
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

      {/* TAB 1: DOWNLOAD TASKS */}
      {activeTab === "downloads" && (
        <div>
          {downloadsLoading ? (
            <div className="p-10 text-center font-tech text-xs text-kine-muted">
              LOADING TRANSMISSION QUEUE...
            </div>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full text-left text-sm">
                <thead className="border-b border-kine-line/10 bg-kine-dock font-tech text-[10px] uppercase tracking-wider text-kine-muted">
                  {downloadTable.getHeaderGroups().map((hg) => (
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
                  {downloadTable.getRowModel().rows.length === 0 ? (
                    <tr>
                      <td colSpan={6} className="px-5 py-12 text-center text-xs text-kine-muted">
                        暂无下载任务，可在「发现与选种」页一键推送至 Transmission
                      </td>
                    </tr>
                  ) : (
                    downloadTable.getRowModel().rows.map((row) => (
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
      )}

      {/* TAB 2: HARDLINK TRANSFER HISTORY */}
      {activeTab === "transfers" && (
        <div>
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-kine-line/10 bg-kine-surface px-5 py-3">
            <span className="font-tech text-[10px] uppercase tracking-[0.2em] text-kine-secondary">
              同盘硬链接入库记录（PATCHBAY）
            </span>
            <div className="flex items-center gap-1 text-xs">
              {(
                [
                  { id: "all", label: "全部" },
                  { id: "linked", label: "成功" },
                  { id: "manual_pending", label: "待人工" },
                  { id: "failed", label: "失败" },
                ] as const
              ).map((st) => (
                <button
                  key={st.id}
                  type="button"
                  onClick={() => setTransferStatusFilter(st.id)}
                  className={`rounded px-2.5 py-1 transition ${
                    transferStatusFilter === st.id
                      ? "bg-kine-accent/14 text-kine-accent-text ring-1 ring-kine-accent/35"
                      : "text-kine-muted hover:bg-kine-surface-active hover:text-kine-body"
                  }`}
                >
                  {st.label}
                </button>
              ))}
            </div>
          </div>

          {transfersLoading ? (
            <div className="p-10 text-center font-tech text-xs text-kine-muted">
              LOADING TRANSFER HISTORY...
            </div>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full text-left text-sm">
                <thead className="border-b border-kine-line/10 bg-kine-dock font-tech text-[10px] uppercase tracking-wider text-kine-muted">
                  {transferTable.getHeaderGroups().map((hg) => (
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
                  {transferTable.getRowModel().rows.length === 0 ? (
                    <tr>
                      <td colSpan={4} className="px-5 py-12 text-center text-xs text-kine-muted">
                        暂无硬链接整理历史
                      </td>
                    </tr>
                  ) : (
                    transferTable.getRowModel().rows.map((row) => (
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
      )}

      {/* TAB 3: MANUAL PENDING RESOLUTION QUEUE */}
      {activeTab === "pending" && (
        <div className="p-5">
          {pendingLoading ? (
            <div className="py-10 text-center font-tech text-xs text-kine-muted">
              LOADING PENDING QUEUE...
            </div>
          ) : pendingTransfers.length === 0 ? (
            <div className="border border-kine-line/10 bg-kine-surface px-6 py-16 text-center">
              <CheckCircle2 className="mx-auto h-8 w-8 text-kine-sage/80" />
              <p className="mt-3 font-editorial text-lg text-kine-ink">待人工识别队列已清空</p>
              <p className="mt-1.5 text-xs text-kine-muted">
                所有高置信度下载文件均已自动硬链接入库，低置信度或未匹配到 TMDB 的文件会出现在这里
              </p>
            </div>
          ) : (
            <div className="space-y-4">
              {pendingTransfers.map((item) => (
                <PendingResolveCard
                  key={item.id}
                  item={item}
                  onResolved={handleResolved}
                  onError={(msg) => setBanner({ ok: false, text: msg })}
                />
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

interface PendingResolveCardProps {
  item: MediaTransfer;
  onResolved: (res: MediaTransfer) => void;
  onError: (msg: string) => void;
}

function PendingResolveCard({ item, onResolved, onError }: PendingResolveCardProps) {
  const [mediaType, setMediaType] = useState<MediaType>(
    item.media_type === "tv" ? "tv" : "movie",
  );
  const [tmdbId, setTmdbId] = useState(item.tmdb_id ? String(item.tmdb_id) : "");
  const [season, setSeason] = useState(item.season != null ? String(item.season) : "");
  const [episode, setEpisode] = useState(item.episode != null ? String(item.episode) : "");
  const [showTmdbLookup, setShowTmdbLookup] = useState(false);
  const [lookupQuery, setLookupQuery] = useState("");
  const [lookupResults, setLookupResults] = useState<TmdbSearchResult[]>([]);
  const [lookupBusy, setLookupBusy] = useState(false);

  const resolveMutation = useMutation({
    mutationFn: () => {
      const parsedTmdbId = Number(tmdbId.trim());
      if (!Number.isInteger(parsedTmdbId) || parsedTmdbId <= 0) {
        throw new Error("请输入有效的 TMDB ID（正整数）");
      }
      const parsedSeason = season.trim() ? Number(season.trim()) : null;
      const parsedEpisode = episode.trim() ? Number(episode.trim()) : null;
      return api.resolveTransfer(item.id, {
        tmdb_id: parsedTmdbId,
        media_type: mediaType,
        season: mediaType === "tv" ? parsedSeason : null,
        episode: mediaType === "tv" ? parsedEpisode : null,
      });
    },
    onSuccess: (res) => onResolved(res),
    onError: (err) => onError(extractErrorMessage(err, "重新整理失败")),
  });

  const runTmdbLookup = async () => {
    const q = lookupQuery.trim();
    if (!q) return;
    setLookupBusy(true);
    try {
      const list = await api.tmdbSearch(q, mediaType);
      setLookupResults(list.slice(0, 6));
    } catch (err) {
      onError(extractErrorMessage(err, "TMDB 辅助检索失败"));
    } finally {
      setLookupBusy(false);
    }
  };

  return (
    <div className="space-y-3.5 rounded border border-kine-accent/35 bg-kine-banner-warn p-4">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0 flex-1 space-y-1.5">
          <div className="flex items-center gap-2">
            <Badge className="bg-kine-accent/18 text-kine-accent-text ring-kine-accent/40 font-tech">
              <AlertCircle className="h-3 w-3" /> PENDING #{item.id}
            </Badge>
            <span className="font-tech text-[10px] text-kine-muted">
              {formatDateTime(item.created_at)}
            </span>
          </div>
          <div className="rounded border border-kine-line/10 bg-kine-bg px-3 py-2 font-tech break-all text-xs text-kine-ink">
            {item.source_path}
          </div>
          {item.error_msg && <div className="text-xs text-kine-accent">原因：{item.error_msg}</div>}
        </div>

        <button
          type="button"
          onClick={() => setShowTmdbLookup((v) => !v)}
          className="kine-btn-ghost py-1.5"
        >
          <Search className="h-3.5 w-3.5 text-kine-accent" />
          辅助查 TMDB ID
        </button>
      </div>

      {/* Inline TMDB lookup helper */}
      {showTmdbLookup && (
        <div className="space-y-2.5 rounded border border-kine-line/12 bg-kine-bg p-3">
          <div className="flex gap-2">
            <input
              type="text"
              value={lookupQuery}
              onChange={(e) => setLookupQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  runTmdbLookup();
                }
              }}
              placeholder="输入片名检索 TMDB ID..."
              className="kine-input py-1.5 text-xs"
            />
            <button
              type="button"
              disabled={lookupBusy}
              onClick={runTmdbLookup}
              className="kine-btn-primary shrink-0 px-3 py-1.5"
            >
              {lookupBusy ? "检索中..." : "查找"}
            </button>
          </div>
          {lookupResults.length > 0 && (
            <div className="grid gap-1.5 sm:grid-cols-2">
              {lookupResults.map((r) => (
                <button
                  key={`${r.media_type}-${r.tmdb_id}`}
                  type="button"
                  onClick={() => {
                    setTmdbId(String(r.tmdb_id));
                    setMediaType(r.media_type === "tv" ? "tv" : "movie");
                    setShowTmdbLookup(false);
                  }}
                  className="flex items-center justify-between rounded border border-kine-line/10 bg-kine-surface-2 px-2.5 py-1.5 text-left text-xs transition hover:border-kine-accent"
                >
                  <span className="truncate text-kine-body">
                    {r.title} {r.year ? `(${r.year})` : ""}
                  </span>
                  <span className="ml-2 shrink-0 font-tech text-[11px] text-kine-accent">
                    #{r.tmdb_id}
                  </span>
                </button>
              ))}
            </div>
          )}
        </div>
      )}

      {/* Inline Resolution Form */}
      <form
        className="grid gap-3 sm:grid-cols-12 sm:items-end"
        onSubmit={(e) => {
          e.preventDefault();
          resolveMutation.mutate();
        }}
      >
        <div className="sm:col-span-3">
          <label className="mb-1 block font-tech text-[10px] uppercase tracking-wider text-kine-muted">
            媒体类型
          </label>
          <select
            value={mediaType}
            onChange={(e) => setMediaType(e.target.value as MediaType)}
            className="kine-select w-full py-2"
          >
            <option value="movie">电影 (movie)</option>
            <option value="tv">剧集 (tv)</option>
          </select>
        </div>

        <div className="sm:col-span-3">
          <label className="mb-1 block font-tech text-[10px] uppercase tracking-wider text-kine-muted">
            TMDB ID（必填）
          </label>
          <input
            type="number"
            min={1}
            required
            placeholder="例如 693134"
            value={tmdbId}
            onChange={(e) => setTmdbId(e.target.value)}
            className="kine-input font-tech text-xs"
          />
        </div>

        <div className="sm:col-span-2">
          <label className="mb-1 block font-tech text-[10px] uppercase tracking-wider text-kine-muted">
            季数（剧集）
          </label>
          <input
            type="number"
            min={0}
            disabled={mediaType !== "tv"}
            placeholder="1"
            value={season}
            onChange={(e) => setSeason(e.target.value)}
            className="kine-input font-tech text-xs"
          />
        </div>

        <div className="sm:col-span-2">
          <label className="mb-1 block font-tech text-[10px] uppercase tracking-wider text-kine-muted">
            集数（剧集）
          </label>
          <input
            type="number"
            min={0}
            disabled={mediaType !== "tv"}
            placeholder="1"
            value={episode}
            onChange={(e) => setEpisode(e.target.value)}
            className="kine-input font-tech text-xs"
          />
        </div>

        <div className="sm:col-span-2">
          <button
            type="submit"
            disabled={resolveMutation.isPending}
            className="kine-btn-primary w-full py-2"
          >
            <Wrench className="h-3.5 w-3.5" />
            {resolveMutation.isPending ? "整理中..." : "重新整理"}
          </button>
        </div>
      </form>
    </div>
  );
}
