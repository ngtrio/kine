import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, Plus, Save, SlidersHorizontal, Star, Trash2 } from "lucide-react";
import {
  api,
  type HardFilters,
  type ScoringProfile,
  type ScoringWeights,
} from "../../api/client";
import { Badge } from "../Badge";
import { ConfirmModal } from "../ConfirmModal";
import { extractErrorMessage } from "../../lib/format";

const DEFAULT_HARD_FILTERS: HardFilters = {
  exclude_hr: true,
  free_only: false,
  require_chinese_sub: false,
  min_seeders: 1,
  min_size_gb: null,
  max_size_gb: null,
  blocked_keywords: ["CAM", "TS", "TC", "HDTS", "DVDSCR", "HC"],
};

const DEFAULT_WEIGHTS: ScoringWeights = {
  resolution: { "2160p": 40, "1080p": 25, "720p": 10 },
  source: { remux: 35, webdl: 25, bluray: 22, webrip: 15 },
  hdr: { dovi: 10, hdr10plus: 8, hdr10: 5 },
  audio: { atmos: 5, dts_hd_ma: 4, truehd: 4 },
  preferred_groups: [
    "WiKi",
    "FRDS",
    "CMCT",
    "CHD",
    "HDS",
    "OurBits",
    "OurTV",
    "PTer",
    "MTeam",
    "ADWeb",
    "HHWEB",
  ],
  preferred_group_bonus: 30,
  promo: { two_x_free: 25, free: 20, half: 8, two_x: 5 },
  seeder_weight: 0.2,
  seeder_cap: 50,
  site_priority_weight: 2.0,
};

function parseCsvList(input: string): string[] {
  return input
    .split(/[,，\n]/)
    .map((s) => s.trim())
    .filter(Boolean);
}

export function ScoringProfilesSection() {
  const queryClient = useQueryClient();
  const { data: profiles = [], isLoading, error } = useQuery({
    queryKey: ["scoring-profiles"],
    queryFn: api.listScoringProfiles,
  });

  const [selectedId, setSelectedId] = useState<number | "new" | null>(null);
  const [name, setName] = useState("");
  const [isDefault, setIsDefault] = useState(false);
  const [filters, setFilters] = useState<HardFilters>(DEFAULT_HARD_FILTERS);
  const [weights, setWeights] = useState<ScoringWeights>(DEFAULT_WEIGHTS);
  const [blockedKeywordsText, setBlockedKeywordsText] = useState("");
  const [preferredGroupsText, setPreferredGroupsText] = useState("");
  const [minSizeText, setMinSizeText] = useState("");
  const [maxSizeText, setMaxSizeText] = useState("");
  const [banner, setBanner] = useState<{ ok: boolean; text: string } | null>(null);

  const loadProfileIntoForm = (p: ScoringProfile) => {
    setSelectedId(p.id);
    setName(p.name);
    setIsDefault(p.is_default);
    setFilters({ ...DEFAULT_HARD_FILTERS, ...p.hard_filters });
    setWeights({
      ...DEFAULT_WEIGHTS,
      ...p.weights,
      resolution: { ...DEFAULT_WEIGHTS.resolution, ...(p.weights.resolution ?? {}) },
      source: { ...DEFAULT_WEIGHTS.source, ...(p.weights.source ?? {}) },
      hdr: { ...DEFAULT_WEIGHTS.hdr, ...(p.weights.hdr ?? {}) },
      audio: { ...DEFAULT_WEIGHTS.audio, ...(p.weights.audio ?? {}) },
      promo: { ...DEFAULT_WEIGHTS.promo, ...(p.weights.promo ?? {}) },
    });
    setBlockedKeywordsText((p.hard_filters.blocked_keywords ?? []).join(", "));
    setPreferredGroupsText((p.weights.preferred_groups ?? []).join(", "));
    setMinSizeText(p.hard_filters.min_size_gb != null ? String(p.hard_filters.min_size_gb) : "");
    setMaxSizeText(p.hard_filters.max_size_gb != null ? String(p.hard_filters.max_size_gb) : "");
  };

  useEffect(() => {
    if (selectedId === null && profiles.length > 0) {
      const def = profiles.find((p) => p.is_default) ?? profiles[0];
      loadProfileIntoForm(def);
    }
  }, [profiles, selectedId]);

  const startNewProfile = () => {
    setBanner(null);
    setSelectedId("new");
    setName("自定义选种档位");
    setIsDefault(false);
    setFilters(DEFAULT_HARD_FILTERS);
    setWeights(DEFAULT_WEIGHTS);
    setBlockedKeywordsText(DEFAULT_HARD_FILTERS.blocked_keywords.join(", "));
    setPreferredGroupsText(DEFAULT_WEIGHTS.preferred_groups.join(", "));
    setMinSizeText("");
    setMaxSizeText("");
  };

  const saveMutation = useMutation({
    mutationFn: async () => {
      const trimmedName = name.trim();
      if (!trimmedName) throw new Error("请输入打分档位名称");

      const hardFilters: HardFilters = {
        ...filters,
        min_seeders: Math.max(0, Number(filters.min_seeders) || 0),
        min_size_gb: minSizeText.trim() ? Number(minSizeText.trim()) : null,
        max_size_gb: maxSizeText.trim() ? Number(maxSizeText.trim()) : null,
        blocked_keywords: parseCsvList(blockedKeywordsText),
      };

      const nextWeights: ScoringWeights = {
        ...weights,
        preferred_groups: parseCsvList(preferredGroupsText),
      };

      if (selectedId === "new" || selectedId === null) {
        return api.createScoringProfile({
          name: trimmedName,
          is_default: isDefault,
          hard_filters: hardFilters,
          weights: nextWeights,
        });
      }
      return api.updateScoringProfile(selectedId, {
        name: trimmedName,
        is_default: isDefault,
        hard_filters: hardFilters,
        weights: nextWeights,
      });
    },
    onSuccess: async (saved) => {
      setBanner({ ok: true, text: `选种档位「${saved.name}」已保存` });
      await queryClient.invalidateQueries({ queryKey: ["scoring-profiles"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
      loadProfileIntoForm(saved);
    },
    onError: (err) => setBanner({ ok: false, text: extractErrorMessage(err, "保存档位失败") }),
  });

  const deleteMutation = useMutation({
    mutationFn: (id: number) => api.deleteScoringProfile(id),
    onSuccess: async () => {
      setConfirmDeleteOpen(false);
      setBanner({ ok: true, text: "已删除选种打分档位" });
      setSelectedId(null);
      await queryClient.invalidateQueries({ queryKey: ["scoring-profiles"] });
      await queryClient.invalidateQueries({ queryKey: ["dashboard"] });
    },
    onError: (err) => {
      setConfirmDeleteOpen(false);
      setBanner({ ok: false, text: extractErrorMessage(err, "删除档位失败") });
    },
  });

  const [confirmDeleteOpen, setConfirmDeleteOpen] = useState(false);

  const setMapWeight = (
    category: "resolution" | "source" | "hdr" | "audio" | "promo",
    key: string,
    val: string,
  ) => {
    setWeights((prev) => ({
      ...prev,
      [category]: {
        ...prev[category],
        [key]: Number(val) || 0,
      },
    }));
  };

  if (isLoading) {
    return <div className="py-8 font-tech text-xs text-kine-muted">LOADING SCORING PROFILES...</div>;
  }
  if (error) {
    return (
      <div className="rounded border border-kine-crimson/40 bg-kine-crimson/12 p-4 text-xs text-kine-crimson-text">
        加载打分档位失败：{extractErrorMessage(error)}
      </div>
    );
  }

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h3 className="font-editorial text-lg text-kine-ink">选种硬过滤与加权打分档位</h3>
          <p className="text-xs text-kine-muted">
            Stage 1 硬过滤先剔除不达标种子，Stage 2 对通过项进行多维度打分并生成 ScoreBreakdown
          </p>
        </div>
        <button type="button" onClick={startNewProfile} className="kine-btn-primary py-2">
          <Plus className="h-4 w-4" />
          新建打分档位
        </button>
      </div>

      {banner && (
        <div
          className={`flex items-center justify-between rounded border px-4 py-2.5 text-xs ${
            banner.ok
              ? "border-kine-sage/35 bg-kine-sage/10 text-kine-sage-text"
              : "border-kine-crimson/40 bg-kine-crimson/12 text-kine-crimson-text"
          }`}
        >
          <span className="inline-flex items-center gap-1.5">
            {banner.ok && <Check className="h-3.5 w-3.5" />}
            {banner.text}
          </span>
          <button
            type="button"
            onClick={() => setBanner(null)}
            className="font-tech text-[10px] text-kine-secondary hover:text-kine-ink"
          >
            关闭
          </button>
        </div>
      )}

      <div className="grid gap-5 lg:grid-cols-12">
        {/* Left profile list */}
        <div className="space-y-2 lg:col-span-3">
          {profiles.map((p) => {
            const active = selectedId === p.id;
            return (
              <button
                key={p.id}
                type="button"
                onClick={() => {
                  setBanner(null);
                  loadProfileIntoForm(p);
                }}
                className={`flex w-full items-center justify-between rounded border px-3.5 py-3 text-left transition ${
                  active
                    ? "border-kine-accent/60 bg-kine-surface-active text-kine-ink"
                    : "border-kine-line/10 bg-kine-surface text-kine-secondary hover:border-kine-line/25"
                }`}
              >
                <div className="min-w-0">
                  <div className="truncate text-sm font-medium">{p.name}</div>
                  <div className="mt-0.5 font-tech text-[10px] text-kine-muted">
                    {p.hard_filters.free_only ? "仅限 FREE · " : ""}
                    {p.hard_filters.exclude_hr ? "排 HR" : "允许 HR"}
                  </div>
                </div>
                {p.is_default && (
                  <Badge className="shrink-0 bg-kine-accent/18 text-kine-accent-text ring-kine-accent/40">
                    <Star className="h-2.5 w-2.5" /> 默认
                  </Badge>
                )}
              </button>
            );
          })}
          {selectedId === "new" && (
            <div className="rounded border border-dashed border-kine-accent/60 bg-kine-surface-active px-3.5 py-3 text-sm font-medium text-kine-accent-text">
              + 正在新建档位
            </div>
          )}
        </div>

        {/* Right editor form */}
        <form
          className="space-y-5 rounded border border-kine-line/12 bg-kine-surface p-5 lg:col-span-9"
          onSubmit={(e) => {
            e.preventDefault();
            setBanner(null);
            saveMutation.mutate();
          }}
        >
          <div className="flex flex-wrap items-center justify-between gap-3 border-b border-kine-line/10 pb-4">
            <div className="flex items-center gap-2 font-editorial text-base text-kine-ink">
              <SlidersHorizontal className="h-4 w-4 text-kine-accent" />
              {selectedId === "new" ? "新建打分档位" : `编辑档位：${name}`}
            </div>
            <div className="flex items-center gap-2">
              {typeof selectedId === "number" && profiles.length > 1 && (
                <button
                  type="button"
                  disabled={deleteMutation.isPending}
                  onClick={() => setConfirmDeleteOpen(true)}
                  className="inline-flex items-center gap-1 rounded border border-kine-line/15 px-3 py-1.5 text-xs text-kine-secondary transition hover:border-kine-crimson hover:text-kine-crimson-text"
                >
                  <Trash2 className="h-3.5 w-3.5" /> 删除
                </button>
              )}
              <button
                type="submit"
                disabled={saveMutation.isPending}
                className="kine-btn-primary px-4 py-1.5"
              >
                <Save className="h-3.5 w-3.5" />
                {saveMutation.isPending ? "保存中..." : "保存档位"}
              </button>
            </div>
          </div>

          {/* Basic Info */}
          <div className="grid gap-4 sm:grid-cols-2">
            <div>
              <label className="mb-1.5 block text-xs text-kine-secondary">档位名称</label>
              <input
                type="text"
                required
                value={name}
                onChange={(e) => setName(e.target.value)}
                className="kine-input"
              />
            </div>
            <div className="flex items-end">
              <label className="flex w-full cursor-pointer items-center justify-between rounded border border-kine-line/10 bg-kine-bg px-3.5 py-2">
                <span className="text-xs text-kine-body">设为系统默认档位</span>
                <input
                  type="checkbox"
                  checked={isDefault}
                  onChange={(e) => setIsDefault(e.target.checked)}
                  className="kine-check"
                />
              </label>
            </div>
          </div>

          {/* Stage 1: Hard Filters */}
          <div className="space-y-3 rounded border border-kine-line/10 bg-kine-dock p-4">
            <h4 className="font-tech text-[11px] uppercase tracking-[0.18em] text-kine-accent">
              STAGE 1 // 硬过滤条件（不满足则直接淘汰）
            </h4>
            <div className="grid gap-2.5 sm:grid-cols-3">
              <label className="flex cursor-pointer items-center justify-between rounded border border-kine-line/10 bg-kine-surface-2 px-3 py-2">
                <span className="text-xs text-kine-body">排除 H&amp;R 种子</span>
                <input
                  type="checkbox"
                  checked={filters.exclude_hr}
                  onChange={(e) => setFilters({ ...filters, exclude_hr: e.target.checked })}
                  className="kine-check"
                />
              </label>
              <label className="flex cursor-pointer items-center justify-between rounded border border-kine-line/10 bg-kine-surface-2 px-3 py-2">
                <span className="text-xs text-kine-body">仅限 Free / 2xFree</span>
                <input
                  type="checkbox"
                  checked={filters.free_only}
                  onChange={(e) => setFilters({ ...filters, free_only: e.target.checked })}
                  className="kine-check"
                />
              </label>
              <label className="flex cursor-pointer items-center justify-between rounded border border-kine-line/10 bg-kine-surface-2 px-3 py-2">
                <span className="text-xs text-kine-body">必须含中文字幕</span>
                <input
                  type="checkbox"
                  checked={filters.require_chinese_sub}
                  onChange={(e) =>
                    setFilters({ ...filters, require_chinese_sub: e.target.checked })
                  }
                  className="kine-check"
                />
              </label>
            </div>

            <div className="grid gap-3 sm:grid-cols-3">
              <div>
                <label className="mb-1 block text-[11px] text-kine-muted">
                  最少做种数（min_seeders）
                </label>
                <input
                  type="number"
                  min={0}
                  value={filters.min_seeders}
                  onChange={(e) =>
                    setFilters({ ...filters, min_seeders: Number(e.target.value) || 0 })
                  }
                  className="kine-input py-1.5 font-tech text-xs"
                />
              </div>
              <div>
                <label className="mb-1 block text-[11px] text-kine-muted">
                  最小体积 GB（留空不限）
                </label>
                <input
                  type="number"
                  step="0.5"
                  min={0}
                  placeholder="不限"
                  value={minSizeText}
                  onChange={(e) => setMinSizeText(e.target.value)}
                  className="kine-input py-1.5 font-tech text-xs"
                />
              </div>
              <div>
                <label className="mb-1 block text-[11px] text-kine-muted">
                  最大体积 GB（留空不限）
                </label>
                <input
                  type="number"
                  step="0.5"
                  min={0}
                  placeholder="不限"
                  value={maxSizeText}
                  onChange={(e) => setMaxSizeText(e.target.value)}
                  className="kine-input py-1.5 font-tech text-xs"
                />
              </div>
            </div>

            <div>
              <label className="mb-1 block text-[11px] text-kine-muted">
                排除关键字（逗号分隔，例如 CAM, TS, TC, HDTS, DVDSCR, HC, REMUX）
              </label>
              <input
                type="text"
                value={blockedKeywordsText}
                onChange={(e) => setBlockedKeywordsText(e.target.value)}
                className="kine-input font-tech text-xs"
              />
            </div>
          </div>

          {/* Stage 2: Scoring Weights */}
          <div className="space-y-4 rounded border border-kine-line/10 bg-kine-dock p-4">
            <h4 className="font-tech text-[11px] uppercase tracking-[0.18em] text-kine-sage">
              STAGE 2 // 多维度加权打分权重
            </h4>

            <div>
              <div className="mb-1.5 text-xs font-medium text-kine-secondary">分辨率权重</div>
              <div className="grid gap-3 sm:grid-cols-3">
                {(["2160p", "1080p", "720p"] as const).map((k) => (
                  <label key={k} className="block">
                    <span className="mb-1 block font-tech text-[11px] text-kine-muted">{k}</span>
                    <input
                      type="number"
                      step="1"
                      value={weights.resolution[k] ?? 0}
                      onChange={(e) => setMapWeight("resolution", k, e.target.value)}
                      className="kine-input py-1.5 font-tech text-xs"
                    />
                  </label>
                ))}
              </div>
            </div>

            <div>
              <div className="mb-1.5 text-xs font-medium text-kine-secondary">片源介质权重</div>
              <div className="grid gap-3 sm:grid-cols-4">
                {(
                  [
                    { key: "remux", label: "REMUX" },
                    { key: "webdl", label: "WEB-DL" },
                    { key: "bluray", label: "BluRay" },
                    { key: "webrip", label: "WEBRip" },
                  ] as const
                ).map((item) => (
                  <label key={item.key} className="block">
                    <span className="mb-1 block font-tech text-[11px] text-kine-muted">
                      {item.label}
                    </span>
                    <input
                      type="number"
                      step="1"
                      value={weights.source[item.key] ?? 0}
                      onChange={(e) => setMapWeight("source", item.key, e.target.value)}
                      className="kine-input py-1.5 font-tech text-xs"
                    />
                  </label>
                ))}
              </div>
            </div>

            <div>
              <div className="mb-1.5 text-xs font-medium text-kine-secondary">促销优惠权重</div>
              <div className="grid gap-3 sm:grid-cols-4">
                {(
                  [
                    { key: "two_x_free", label: "2xFree" },
                    { key: "free", label: "Free" },
                    { key: "half", label: "50%" },
                    { key: "two_x", label: "2xUp" },
                  ] as const
                ).map((item) => (
                  <label key={item.key} className="block">
                    <span className="mb-1 block font-tech text-[11px] text-kine-muted">
                      {item.label}
                    </span>
                    <input
                      type="number"
                      step="1"
                      value={weights.promo[item.key] ?? 0}
                      onChange={(e) => setMapWeight("promo", item.key, e.target.value)}
                      className="kine-input py-1.5 font-tech text-xs"
                    />
                  </label>
                ))}
              </div>
            </div>

            <div className="grid gap-4 sm:grid-cols-2">
              <div>
                <div className="mb-1.5 text-xs font-medium text-kine-secondary">HDR 动态范围</div>
                <div className="grid grid-cols-3 gap-2">
                  {(
                    [
                      { key: "dovi", label: "DoVi" },
                      { key: "hdr10plus", label: "HDR10+" },
                      { key: "hdr10", label: "HDR10" },
                    ] as const
                  ).map((item) => (
                    <label key={item.key} className="block">
                      <span className="mb-1 block font-tech text-[11px] text-kine-muted">
                        {item.label}
                      </span>
                      <input
                        type="number"
                        step="1"
                        value={weights.hdr[item.key] ?? 0}
                        onChange={(e) => setMapWeight("hdr", item.key, e.target.value)}
                        className="kine-input px-2.5 py-1.5 font-tech text-xs"
                      />
                    </label>
                  ))}
                </div>
              </div>
              <div>
                <div className="mb-1.5 text-xs font-medium text-kine-secondary">全景声 / 次世代音轨</div>
                <div className="grid grid-cols-3 gap-2">
                  {(
                    [
                      { key: "atmos", label: "Atmos" },
                      { key: "dts_hd_ma", label: "DTS-HD" },
                      { key: "truehd", label: "TrueHD" },
                    ] as const
                  ).map((item) => (
                    <label key={item.key} className="block">
                      <span className="mb-1 block font-tech text-[11px] text-kine-muted">
                        {item.label}
                      </span>
                      <input
                        type="number"
                        step="1"
                        value={weights.audio[item.key] ?? 0}
                        onChange={(e) => setMapWeight("audio", item.key, e.target.value)}
                        className="kine-input px-2.5 py-1.5 font-tech text-xs"
                      />
                    </label>
                  ))}
                </div>
              </div>
            </div>

            <div className="grid gap-3 sm:grid-cols-4">
              <div className="sm:col-span-3">
                <label className="mb-1 block text-[11px] text-kine-muted">
                  偏好官组 / 压制组列表（逗号分隔，命中即加分）
                </label>
                <input
                  type="text"
                  value={preferredGroupsText}
                  onChange={(e) => setPreferredGroupsText(e.target.value)}
                  className="kine-input py-1.5 font-tech text-xs"
                />
              </div>
              <div>
                <label className="mb-1 block text-[11px] text-kine-muted">偏好官组加分</label>
                <input
                  type="number"
                  step="1"
                  value={weights.preferred_group_bonus}
                  onChange={(e) =>
                    setWeights({ ...weights, preferred_group_bonus: Number(e.target.value) || 0 })
                  }
                  className="kine-input py-1.5 font-tech text-xs"
                />
              </div>
            </div>

            <div className="grid gap-3 sm:grid-cols-3">
              <div>
                <label className="mb-1 block text-[11px] text-kine-muted">
                  单做种加分（seeder_weight）
                </label>
                <input
                  type="number"
                  step="0.05"
                  value={weights.seeder_weight}
                  onChange={(e) =>
                    setWeights({ ...weights, seeder_weight: Number(e.target.value) || 0 })
                  }
                  className="kine-input py-1.5 font-tech text-xs"
                />
              </div>
              <div>
                <label className="mb-1 block text-[11px] text-kine-muted">
                  做种计分上限（seeder_cap）
                </label>
                <input
                  type="number"
                  step="5"
                  min={0}
                  value={weights.seeder_cap}
                  onChange={(e) =>
                    setWeights({ ...weights, seeder_cap: Number(e.target.value) || 0 })
                  }
                  className="kine-input py-1.5 font-tech text-xs"
                />
              </div>
              <div>
                <label className="mb-1 block text-[11px] text-kine-muted">
                  站点优先级系数（site_priority_weight）
                </label>
                <input
                  type="number"
                  step="0.5"
                  value={weights.site_priority_weight}
                  onChange={(e) =>
                    setWeights({ ...weights, site_priority_weight: Number(e.target.value) || 0 })
                  }
                  className="kine-input py-1.5 font-tech text-xs"
                />
              </div>
            </div>
          </div>
        </form>
      </div>

      <ConfirmModal
        open={confirmDeleteOpen && typeof selectedId === "number"}
        onClose={() => setConfirmDeleteOpen(false)}
        onConfirm={() => {
          if (typeof selectedId === "number") deleteMutation.mutate(selectedId);
        }}
        title="删除选种打分档位"
        description={`确定删除打分档位「${name}」？引用该档位的订阅将回退到默认档位。`}
        confirmLabel="确认删除"
        pendingLabel="删除中..."
        pending={deleteMutation.isPending}
      />
    </div>
  );
}
